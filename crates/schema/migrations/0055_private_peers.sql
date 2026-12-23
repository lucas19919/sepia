-- Private hosts pinned per source (product.md, P40, PR 102).
--
-- In production (`SEPIA_PROD=1`) a source's connector reaches a private address, such as a firm's NAS on Tailscale
-- (`100.64.0.0/10`), WireGuard or its LAN, only when an admin has pinned exactly that `host:port` for that source here.
-- One pin a source. A cloud's metadata service is never pinned, and this machine isn't either. Pinning and unpinning
-- are for whoever may manage sources, and each is on the audit log; `pinned_by` and `pinned_at` say who and when.
CREATE TABLE IF NOT EXISTS sepia.private_peers (
    source text PRIMARY KEY,
    host text NOT NULL,
    port integer NOT NULL,
    pinned_by text NOT NULL,
    pinned_at timestamptz NOT NULL DEFAULT now()
);
