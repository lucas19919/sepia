A self-signed certificate and its key for `localhost`, made with `openssl req -x509` for the governed views tests'
TLS checks (`crates/http/tests/governed.rs`). They guard nothing: the key is public on purpose, and only a test uses
it. Never point `SEPIA_SQL_TLS_CERT` or `SEPIA_SQL_TLS_KEY` at these.
