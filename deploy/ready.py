"""Whether Sepia in this container can answer, from its /api/health: exits 0 when it can and 1 when it can't.

deploy/serve.sh waits on it before starting the outbox worker, and deploy/prod's healthcheck runs it. It prints nothing on
success, and on failure only the status, which says nothing about the data either.
"""

import sys
import urllib.error
import urllib.request

URL = "http://127.0.0.1:8787/api/health"

try:
    with urllib.request.urlopen(URL, timeout=5) as answer:
        sys.exit(0 if answer.status == 200 else 1)
except urllib.error.HTTPError as refused:
    print(f"sepia isn't ready: /api/health answered {refused.code}", file=sys.stderr)
except OSError:
    print("sepia isn't answering on port 8787 yet", file=sys.stderr)
sys.exit(1)
