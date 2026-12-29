"""Reading and making email messages, the same for every way mail comes and goes: IMAP and SMTP (`mail.py`), JMAP
(`jmap.py`), Gmail and Microsoft 365. A message read is parsed from its RFC 5322 bytes into what the worker needs: the
ids it answers and refers to, who it's from and to, its own words without what it quotes, its HTML as it came, its
thread id, and the name, type and size of each file it carries. A message sent carries only files checked here.
"""

import base64
import email.policy
import html
import re
from datetime import timezone
from email.message import EmailMessage
from email.parser import BytesParser
from email.utils import getaddresses, parseaddr, parsedate_to_datetime

from .base import OwnError
from .markup import without_elements, without_tags

ADDRESS = re.compile(r"[^@\s<>,;:\"()\[\]\\]+@[^@\s<>,;:\"()\[\]\\]+\.[^@\s<>,;:\"()\[\]\\]+")
# The longest reply text kept, in characters. A longer one is cut, and says so.
LONGEST_TEXT = 20000
# The longest HTML part kept, in characters, and the most of any body its words are looked for in. And the most files
# and copies listed or sent.
LONGEST_HTML = 300000
MOST_FILES = 20
MOST_COPIES = 50
MESSAGE_IDS = re.compile(r"<([^<>\s]{1,300})>")
# Where a reply starts quoting what it answers: a line saying who wrote it, or a block of `>` lines.
QUOTE_STARTS = re.compile(
    r"^(On .{1,200}wrote:\s*$|Am .{1,200}schrieb .{0,200}:\s*$|-{2,} ?Original Message ?-{2,}|-{2,} ?Ursprüngliche Nachricht ?-{2,}|From: .+$)",
    re.IGNORECASE,
)
# What one message, and one answer from a mail service's API, may weigh when it's downloaded.
LONGEST_MESSAGE = 25 * 1024 * 1024
LONGEST_ANSWER = 16 * 1024 * 1024


class MailError(OwnError):
    """Something about a message or its login. It holds Sepia's own words, never the login or an address."""


class Unreadable(MailError):
    """One message that's more than Sepia reads, while its server gives the others."""


# What may go with a message: a finalized record's document, which the outbox adds from Sepia's own store.
MOST_ATTACHMENTS = 5
LARGEST_ATTACHMENTS = 20 * 1024 * 1024


def attachments_of(params: dict) -> list[tuple[str, str, bytes]]:
    """The files a call sends with its message, as (name, type, bytes), checked so that none can add headers or parts
    of its own. The outbox puts them in `attachments`, never a model or a person."""
    given = params.get("attachments")
    if not given:
        return []
    if not isinstance(given, list) or len(given) > MOST_ATTACHMENTS:
        raise MailError(f"a message carries at most {MOST_ATTACHMENTS} files, given as a list, so nothing was sent")
    out, total = [], 0
    for item in given:
        name = str((item or {}).get("filename") or "")
        kind = str((item or {}).get("mime_type") or "application/octet-stream").lower()
        if not re.fullmatch(r"[\w .,()+-]{1,180}", name) or name.startswith("."):
            raise MailError("a file's name holds characters a file name can't, so nothing was sent")
        if not re.fullmatch(r"[a-z]+/[a-z0-9.+-]+", kind):
            raise MailError("a file's type isn't one a message can carry, so nothing was sent")
        try:
            data = base64.b64decode(str(item.get("content_base64") or ""), validate=True)
        except (ValueError, TypeError):
            raise MailError("a file couldn't be read, so nothing was sent") from None
        total += len(data)
        if total > LARGEST_ATTACHMENTS:
            raise MailError("the files are larger than 20 MB together, so nothing was sent")
        out.append((name, kind, data))
    return out


def body_text(message: EmailMessage) -> str:
    """A composed message's text, whether or not files go with it."""
    part = message.get_body(("plain",))
    return part.get_content() if part is not None else ""


def files_of(message: EmailMessage) -> list[tuple[str, str, bytes]]:
    """The files a composed message carries, as (name, type, bytes)."""
    return [(p.get_filename() or "file", p.get_content_type(), p.get_content()) for p in message.iter_attachments()]


def _address(value, what: str) -> str:
    if not isinstance(value, str) or not ADDRESS.fullmatch(value.strip()):
        raise MailError(f"{what} isn't one email address, so nothing was sent")
    return value.strip()


def _clean(text: str) -> str:
    """Text the store can keep: no NUL or other control characters but line breaks and tabs."""
    return "".join(c for c in text if c in "\n\t" or (ord(c) >= 32 and ord(c) != 127))


def _text_of(message) -> tuple[str, bool]:
    """A message's words: its plain text, or its HTML's text when it has nothing plainer. Only the first
    `LONGEST_HTML` characters are looked at, and it says whether there were more."""
    body = message.get_body(("plain", "html"))
    if body is None:
        return "", False
    try:
        content = body.get_content()
    except (LookupError, ValueError):
        content = body.get_payload(decode=True) or b""
        content = content.decode("utf-8", "replace") if isinstance(content, bytes) else str(content)
    if not isinstance(content, str):
        content = str(content)
    more, content = len(content) > LONGEST_HTML, content[:LONGEST_HTML]
    if body.get_content_subtype() == "html":
        if more and content.rfind("<") > content.rfind(">"):
            # The tag the cut went through isn't words.
            content = content[:content.rfind("<")]
        content = without_elements(content, ("script", "style", "head"), " ")
        content = re.sub(r"(?i)<br\s*/?>|</p>|</div>|</li>|</tr>", "\n", content)
        content = without_elements(content, ("blockquote",), "\n> \n")
        content = html.unescape(without_tags(content, ""))
    return content.replace("\r\n", "\n").replace("\r", "\n"), more


def _html_of(message) -> str | None:
    """A message's HTML part as it came, decoded, or None when it has none. Making it safe to show is the engine's."""
    part = message.get_body(("html",))
    if part is None:
        return None
    try:
        content = part.get_content()
    except (LookupError, ValueError):
        content = part.get_payload(decode=True) or b""
        content = content.decode("utf-8", "replace") if isinstance(content, bytes) else str(content)
    if not isinstance(content, str):
        content = str(content)
    return _clean(content.replace("\r\n", "\n").replace("\r", "\n")[:LONGEST_HTML])


def _file_of(part) -> dict:
    """What a file a message carries is: its name, type and size in bytes, whatever it holds."""
    payload = part.get_payload(decode=True)
    name = " ".join(_clean(str(part.get_filename() or "attachment")).split())[:200] or "attachment"
    return {"name": name, "type": part.get_content_type()[:100], "size": len(payload) if isinstance(payload, bytes) else 0}


def _without_quotes(text: str) -> tuple[str, bool, bool]:
    """The reply's own words, without what it quotes of the message it answers. Lines quoted with `>` are left out
    wherever they are, so words written between them stay. A line such as "On ... wrote:" heads a quote: followed by
    `>` lines it's left out with them, and otherwise everything after it is the earlier message, unmarked, and goes.
    Says whether anything was left out, and whether the text was read to its end."""
    lines = text.split("\n")
    # The next line with anything on it, for each line.
    following, after = [], ""
    for line in reversed(lines):
        following.append(after)
        after = line.strip() or after
    following.reverse()
    kept, cut, ended = [], False, True
    for n, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith(">"):
            cut = True
            continue
        if QUOTE_STARTS.match(stripped):
            cut = True
            if following[n].startswith(">"):
                continue
            ended = False
            break
        kept.append(line.rstrip())
    return re.sub(r"\n{3,}", "\n\n", "\n".join(kept).strip()), cut, ended


def read_message(raw: bytes, own_address: str) -> dict:
    """One message as the worker needs it, read from its RFC 5322 bytes, whichever way it came: over IMAP, JMAP, Gmail or
    Microsoft 365. Only ids that end in the domain of `own_address`, the address Sepia sends as, can be Sepia's. A
    message that can't be read is still given, marked `unreadable`, for a person."""
    try:
        message = BytesParser(policy=email.policy.default).parsebytes(raw)
        own = own_address.rsplit("@", 1)[1].lower()
        answers = []
        replying = MESSAGE_IDS.findall(str(message.get("In-Reply-To") or ""))
        referenced = list(reversed(MESSAGE_IDS.findall(str(message.get("References") or ""))))
        refers_to = []
        for found in replying + referenced:
            local, _, domain = found.rpartition("@")
            if local and domain.lower() == own and local not in answers:
                answers.append(local)
            if found not in refers_to:
                refers_to.append(found)
        recipients, copied = [], []
        for header in ("To", "Cc"):
            for _, address in getaddresses([str(value) for value in message.get_all(header) or []]):
                if ADDRESS.fullmatch(address or "") and address.lower() not in recipients:
                    recipients.append(address.lower())
                if header == "Cc" and ADDRESS.fullmatch(address or "") and address.lower() not in copied:
                    copied.append(address.lower())
        sender = parseaddr(str(message.get("From") or ""))[1]
        subject = " ".join(str(message.get("Subject") or "").split())[:300]
        words, more = _text_of(message)
        text, quoted, ended = _without_quotes(words)
        # What lies past the most that's looked at only matters when it could still be the reply's own words.
        truncated = len(text) > LONGEST_TEXT or (more and ended)
        sent_at = None
        if message.get("Date"):
            try:
                sent_at = parsedate_to_datetime(str(message["Date"])).astimezone(timezone.utc).isoformat()
            except (TypeError, ValueError, OverflowError):
                sent_at = None
        auto = str(message.get("Auto-Submitted") or "no").strip().lower()
        precedence = str(message.get("Precedence") or "").strip().lower()
        automatic = auto != "no" or precedence in ("auto_reply", "bulk", "junk", "list") or message.get("X-Autoreply") is not None
        raw_attachments = list(message.iter_attachments()) if message.is_multipart() else []
        files = [_file_of(part) for part in raw_attachments[:MOST_FILES]]
        extracted_attachments = []
        if raw_attachments:
            from .documents import DocumentError, extract_bytes

            for part in raw_attachments[:10]:
                payload = part.get_payload(decode=True)
                if not payload:
                    continue
                fname = part.get_filename() or "attachment"
                ctype = part.get_content_type()
                try:
                    said = extract_bytes(payload, fname, ctype)
                    if said["scans"]:
                        # Nothing else keeps the file, so it goes along until its scanned pages are read.
                        said["bytes"] = base64.b64encode(payload).decode("ascii")
                    extracted_attachments.append(said)
                except (DocumentError, Exception):
                    # Unsupported binaries (small pictures, zips, etc.) are skipped without failing the reply.
                    continue
        return {
            "message_id": (MESSAGE_IDS.findall(str(message.get("Message-ID") or "")) or [None])[0],
            "answers": answers[:20],
            "refers_to": refers_to[:50],
            "to": recipients[:50],
            "from": sender if ADDRESS.fullmatch(sender or "") else None,
            "subject": _clean(subject),
            "text": _clean(text[:LONGEST_TEXT]),
            "quoted": quoted,
            "truncated": truncated,
            "automatic": automatic,
            "attachments": len(raw_attachments),
            "extracted_attachments": extracted_attachments,
            "sent_at": sent_at,
            "cc": copied[:MOST_COPIES],
            "html": _html_of(message),
            "files": files,
        }
    except Exception as e:  # A message that can't be read is still held for a person, as unreadable.
        return unreadable(type(e).__name__)


def unreadable(why: str) -> dict:
    """What's given in place of a message that can't be read, for a person to open in the mailbox. `why` is a kind of
    error, and never what the message or its server says."""
    text = "Sepia couldn't read this message. Open it in its mailbox."
    return {"message_id": None, "answers": [], "refers_to": [], "to": [], "from": None, "subject": "", "text": text, "unreadable": why, "cc": [], "html": None, "files": []}


def thread_id(value) -> str | None:
    """A thread's id as the mail service gave it, kept short, or None when it gave none."""
    return str(value or "")[:200] or None
