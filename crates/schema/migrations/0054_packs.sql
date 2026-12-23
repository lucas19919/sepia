-- One store for packs (product.md, P39, PR 101): built-in packs, packs a workspace writes and packs an AI writes, in
-- one format and checked by one checker. A pack is its files, by path, as a folder of `samples/apps` holds them:
-- `ontology.yaml`, `app.yaml`, and if it has them `bindings.yaml`, `transforms.yaml`, `connectors/<system>.yaml` and
-- `templates/<file>`. `origin` says where it came from: `builtin` (mirrored from the folder Sepia ships, which stays
-- what installs them), `workspace` or `ai`. Saving one checks it as installing it would, and installing it is a change
-- to the model like any other, reviewed and published in Build's Changes.
--
-- A workspace's or an AI's pack may bring a system's profile, and each operation in it the model didn't have is a
-- write to another system nobody has looked at: it runs only once a person has reviewed it. `reviewed_operations`
-- holds who reviewed each, by `system.operation`, and saving the pack's profiles again empties it.
--
-- `sepia.custom_apps` (migration 41) stays, since a migration never renames, and its rows are copied in as the
-- workspace's packs. Sepia reads and writes only this table from now on.
CREATE TABLE IF NOT EXISTS sepia.packs (
    id text PRIMARY KEY,
    origin text NOT NULL DEFAULT 'workspace',
    name text,
    language text,
    files jsonb NOT NULL DEFAULT '{}'::jsonb,
    reviewed_operations jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_by text,
    updated_at timestamptz DEFAULT now()
);

INSERT INTO sepia.packs (id, origin, name, language, files, created_by, updated_at)
SELECT id,
       'workspace',
       name,
       '0.1',
       jsonb_strip_nulls(jsonb_build_object('ontology.yaml', ontology_yaml, 'app.yaml', app_yaml, 'bindings.yaml', bindings_yaml)),
       created_by,
       updated_at
FROM sepia.custom_apps
ON CONFLICT (id) DO NOTHING;
