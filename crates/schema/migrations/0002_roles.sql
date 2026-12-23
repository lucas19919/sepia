-- Roles: what a person's work is, which decides the spaces their rail shows. A role is navigation, not security: the
-- guard decides every read by the person's clearance, whatever their role is.
CREATE TABLE IF NOT EXISTS sepia.roles (
    id text PRIMARY KEY,
    name text NOT NULL,
    spaces text[] NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now()
);
-- A person's role, by its id. Without one, a person sees every space but Build, and Build too if they may manage.
ALTER TABLE sepia.actors ADD COLUMN IF NOT EXISTS role text;
