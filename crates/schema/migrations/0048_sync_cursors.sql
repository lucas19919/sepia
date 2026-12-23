-- Incremental syncs (product.md, P30, PR 92): where each source table's last read left off, whatever its connector.
--
-- `cursor` is the connector's own and opaque to Sepia: a column's highest value for Postgres, files or Salesforce
-- (`SystemModstamp`), Stripe's last event and creation time. The worker passes it to the connector with the column the
-- binding tracks (`track`), and keeps what the connector gives back. A cursor the system no longer knows, such as a
-- Stripe event older than thirty days, makes the connector read the table whole, and `expired_at` says when that last
-- happened. `reads_since_full` counts reads of changes since the last whole read, as `read_marks` did; a store that has
-- marks there and no cursor here starts from its mark.
CREATE TABLE IF NOT EXISTS sepia.sync_cursors (
    source text NOT NULL,
    entity text NOT NULL,
    track text NOT NULL,
    cursor text,
    reads_since_full integer NOT NULL DEFAULT 0,
    read_at timestamptz NOT NULL DEFAULT now(),
    whole_at timestamptz,
    expired_at timestamptz,
    PRIMARY KEY (source, entity)
);
