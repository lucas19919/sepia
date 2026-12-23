-- The language each person reads Sepia's own screens in, as they chose it in Settings, so it follows them to any
-- device. With no row it's English. The model's own text and the engine's messages aren't affected.
CREATE TABLE IF NOT EXISTS sepia.languages (
    person text PRIMARY KEY REFERENCES sepia.actors (id) ON DELETE CASCADE,
    language text NOT NULL,
    set_at timestamptz NOT NULL DEFAULT now()
);
