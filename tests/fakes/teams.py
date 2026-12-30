"""A local server shaped like Microsoft Teams' Bot Framework, for tests: the sign-in, the Bot Connector and the signing
keys. Sepia gets it as `service_url` and `login_url`, http://127.0.0.1:PORT, and `openid_url`, the same with /openid.
`GET /_posts` and `/_chats` list what it kept, and `POST /_fail` takes a list of how the next calls go wrong.
`POST /_send` {"url", "activity"} posts to Sepia, signed, unless "forge", "issuer", "audience", "service_url",
"expires_in" or "no_token" gets it wrong.

    py -3 tests/fakes/teams.py [--port PORT]     # prints {"port": port}, and runs until stdin closes
"""

import base64
import hashlib
import json
import secrets
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

APP_ID = "4b1c7f2e-5a3d-4e8f-9c0b-1d2e3f4a5b6c"
TENANT = "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d"
SECRET = "teams-fake-client-secret"
SCOPE = "https://api.botframework.com/.default"
ISSUER = "https://api.botframework.com"
KID = "fake-key-1"

# RSA, made here so the fake needs nothing but Python itself.
SMALL_PRIMES = [p for p in range(3, 2000, 2) if all(p % q for q in range(3, int(p ** 0.5) + 1, 2))]


def probable_prime(n: int) -> bool:
    for p in SMALL_PRIMES:
        if n % p == 0:
            return n == p
    d, s = n - 1, 0
    while d % 2 == 0:
        d //= 2
        s += 1
    for _ in range(24):
        x = pow(secrets.randbelow(n - 3) + 2, d, n)
        if x in (1, n - 1):
            continue
        for _ in range(s - 1):
            x = pow(x, 2, n)
            if x == n - 1:
                break
        else:
            return False
    return True


def prime(bits: int) -> int:
    while True:
        candidate = secrets.randbits(bits) | (1 << (bits - 1)) | (1 << (bits - 2)) | 1
        if probable_prime(candidate):
            return candidate


def new_key() -> dict:
    e = 65537
    while True:
        p, q = prime(1024), prime(1024)
        phi = (p - 1) * (q - 1)
        if p != q and phi % e:
            return {"n": p * q, "e": e, "d": pow(e, -1, phi)}


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def as_bytes(number: int) -> bytes:
    return number.to_bytes((number.bit_length() + 7) // 8, "big")


# DER of SHA-256's DigestInfo, before the hash, as RSASSA-PKCS1-v1_5 signs it.
SHA256_INFO = bytes.fromhex("3031300d060960864801650304020105000420")


def sign(key: dict, header: dict, claims: dict) -> str:
    signing_input = f"{b64url(json.dumps(header).encode())}.{b64url(json.dumps(claims).encode())}"
    digest = SHA256_INFO + hashlib.sha256(signing_input.encode()).digest()
    size = (key["n"].bit_length() + 7) // 8
    encoded = b"\x00\x01" + b"\xff" * (size - len(digest) - 3) + b"\x00" + digest
    signature = pow(int.from_bytes(encoded, "big"), key["d"], key["n"]).to_bytes(size, "big")
    return f"{signing_input}.{b64url(signature)}"


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.key = new_key()
        self.forger = None
        self.posts = []
        self.chats = []
        self.failures = []
        self.tokens = set()
        self.next_id = 1000
        self.base = ""


STATE = State()


def send_as_bot_framework(order: dict) -> dict:
    activity = dict(order["activity"])
    activity.setdefault("serviceUrl", STATE.base)
    activity.setdefault("channelId", "msteams")
    with STATE.lock:
        STATE.next_id += 1
        activity.setdefault("id", f"in-{STATE.next_id}")
    headers = {"Content-Type": "application/json"}
    if not order.get("no_token"):
        key = STATE.key
        if order.get("forge"):
            with STATE.lock:
                if STATE.forger is None:
                    STATE.forger = new_key()
                key = STATE.forger
        now = int(time.time())
        claims = {
            "iss": order.get("issuer", ISSUER),
            "aud": order.get("audience", APP_ID),
            "nbf": now - 60,
            "exp": now + int(order.get("expires_in", 3600)),
            "serviceurl": order.get("service_url", activity["serviceUrl"]),
        }
        token = sign(key, {"alg": "RS256", "typ": "JWT", "kid": KID}, claims)
        headers["Authorization"] = f"Bearer {token}"
    request = urllib.request.Request(f"{order['url'].rstrip('/')}/api/teams/messages", data=json.dumps(activity).encode(), method="POST", headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return {"status": response.status, "body": response.read().decode()}
    except urllib.error.HTTPError as error:
        return {"status": error.code, "body": error.read().decode()}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *args):
        pass

    def reply(self, status: int, value, headers=None):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for name, val in (headers or {}).items():
            self.send_header(name, val)
        self.end_headers()
        self.wfile.write(data)

    def read_body(self) -> str:
        length = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(length).decode() if length else ""

    def do_GET(self):
        if self.path == "/_posts":
            with STATE.lock:
                return self.reply(200, list(STATE.posts))
        if self.path == "/_chats":
            with STATE.lock:
                return self.reply(200, list(STATE.chats))
        if self.path == "/openid":
            return self.reply(200, {"issuer": ISSUER, "jwks_uri": f"{STATE.base}/keys", "id_token_signing_alg_values_supported": ["RS256"]})
        if self.path == "/keys":
            key = STATE.key
            return self.reply(200, {"keys": [{"kty": "RSA", "use": "sig", "kid": KID, "n": b64url(as_bytes(key["n"])), "e": b64url(as_bytes(key["e"])), "endorsements": ["msteams"]}]})
        self.reply(404, {"error": {"code": "NotFound"}})

    def do_PUT(self):
        self.connector("PUT", self.read_body())

    def do_POST(self):
        text = self.read_body()
        if self.path == "/_fail":
            with STATE.lock:
                STATE.failures.extend(json.loads(text or "[]"))
            return self.reply(200, {"ok": True})
        if self.path == "/_send":
            return self.reply(200, send_as_bot_framework(json.loads(text)))
        if self.path == f"/{TENANT}/oauth2/v2.0/token":
            form = dict(urllib.parse.parse_qsl(text))
            right = form.get("grant_type") == "client_credentials" and form.get("client_id") == APP_ID and form.get("client_secret") == SECRET and form.get("scope") == SCOPE
            if not right:
                return self.reply(401, {"error": "invalid_client", "error_description": "The client couldn't be signed in."})
            token = f"teams-fake-token-{secrets.token_hex(8)}"
            with STATE.lock:
                STATE.tokens.add(token)
            return self.reply(200, {"token_type": "Bearer", "expires_in": 3599, "access_token": token})
        self.connector("POST", text)

    def connector(self, method: str, text: str):
        parts = [urllib.parse.unquote(p) for p in self.path.split("/")]
        if len(parts) < 3 or parts[1] != "v3" or parts[2] != "conversations":
            return self.reply(404, {"error": {"code": "NotFound"}})
        auth = self.headers.get("Authorization", "")
        with STATE.lock:
            known = auth.startswith("Bearer ") and auth[len("Bearer "):] in STATE.tokens
        if not known:
            return self.reply(401, {"error": {"code": "Unauthorized", "message": "Authorization has been denied for this request."}})
        try:
            body = json.loads(text or "{}")
        except ValueError:
            return self.reply(400, {"error": {"code": "BadSyntax"}})
        if method == "POST" and len(parts) == 3:
            member = (body.get("members") or [{}])[0].get("id", "")
            if not member or body.get("tenantId") != TENANT:
                return self.reply(400, {"error": {"code": "BadArgument"}})
            chat = f"a:chat-{member}"
            with STATE.lock:
                if not any(c["id"] == chat for c in STATE.chats):
                    STATE.chats.append({"id": chat, "member": member})
            return self.reply(201, {"id": chat})
        if len(parts) < 5 or parts[4] != "activities":
            return self.reply(404, {"error": {"code": "NotFound"}})
        conversation = parts[3]
        with STATE.lock:
            failure = STATE.failures.pop(0) if STATE.failures else None
            if failure and "status" in failure:
                pass
            elif method == "PUT" and len(parts) == 6:
                activity = parts[5]
                STATE.posts.append({"method": "update", "conversation": conversation, "id": activity, "body": body})
            elif method == "POST" and len(parts) == 5:
                STATE.next_id += 1
                activity = str(STATE.next_id)
                STATE.posts.append({"method": "send", "conversation": conversation, "id": activity, "body": body})
            else:
                return self.reply(405, {"error": {"code": "MethodNotAllowed"}})
        if failure and "status" in failure:
            return self.reply(failure["status"], {"error": {"code": failure.get("code", "Throttled")}}, {"Retry-After": str(failure.get("retry_after", 1))})
        if failure and failure.get("drop"):
            # Posted, as far as Teams is concerned, but the answer never arrives.
            self.close_connection = True
            return
        self.reply(200 if method == "PUT" else 201, {"id": activity})


def main():
    port = int(sys.argv[sys.argv.index("--port") + 1]) if "--port" in sys.argv else 0
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    STATE.base = f"http://127.0.0.1:{server.server_address[1]}"
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"port": server.server_address[1]}), flush=True)
    sys.stdin.read()
    server.shutdown()


if __name__ == "__main__":
    main()
