-- Following a link backwards, such as from a part to its order lines, finds just those: `links_to` gives everything that
-- leads to the part, of which there can be thousands.
CREATE INDEX IF NOT EXISTS links_back ON sepia.links (to_type, link, to_id, from_type, from_id);
