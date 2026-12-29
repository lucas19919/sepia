"""Taking the tags out of HTML that anyone may have written, in time that grows with its length and no faster.

A pattern such as `<[^>]*>` looks to the end of the text again from every `<` when none is ever closed, which takes
minutes for a few megabytes. So each pattern here is only tried where what closes it is known to follow.
"""

import re

_TAG = re.compile(r"<[^>]*>")


def without_elements(text: str, names: tuple[str, ...], put: str) -> str:
    """The text with each of these elements, and all it holds, turned into `put`. One that's never closed stays."""
    opening = re.compile(rf"<({'|'.join(names)})\b", re.IGNORECASE)
    closing = {name: re.compile(rf"</{name}>", re.IGNORECASE) for name in names}
    out, kept, at = [], 0, 0
    while found := opening.search(text, at):
        name = found.group(1).lower()
        at = found.end()
        # Once nothing further on closes an element, nothing closes a later one of its name either.
        end = closing[name].search(text, at) if name in closing else None
        if end is None:
            closing.pop(name, None)
            continue
        out += [text[kept:found.start()], put]
        kept = at = end.end()
    return "".join([*out, text[kept:]])


def without_tags(text: str, put: str) -> str:
    """The text with each tag turned into `put`. A `<` that's never closed stays, as it isn't a tag."""
    end = text.rfind(">") + 1
    return _TAG.sub(lambda _: put, text[:end]) + text[end:]
