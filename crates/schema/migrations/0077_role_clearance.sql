-- What someone added in a role may read, unless they're given something else. It's copied onto the person as they're
-- added, and the guard still decides every read by the person's own clearance: changing it here changes nobody's.
-- Empty is the model's lowest level, and no compartment.
ALTER TABLE sepia.roles ADD COLUMN IF NOT EXISTS level text;
ALTER TABLE sepia.roles ADD COLUMN IF NOT EXISTS compartments text[];
