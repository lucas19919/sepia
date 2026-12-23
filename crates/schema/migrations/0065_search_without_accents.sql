-- Search finds a name however its accents are typed (PR 133): `Pena` finds `Peña`, and `Елкин` finds `Ёлкин`. An entry
-- whose text isn't plain Latin keeps its words without accents too, at its own level like the rest of it. The next sync
-- fills them for what's already there. Only added.
ALTER TABLE sepia.search ADD COLUMN IF NOT EXISTS folded tsvector;
CREATE INDEX IF NOT EXISTS search_folded ON sepia.search USING gin (folded);
