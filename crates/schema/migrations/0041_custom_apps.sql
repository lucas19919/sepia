-- Apps a workspace writes (product.md, P16, PR 78): packs kept in Sepia rather than in a folder beside it, offered in
-- Build's Apps beside the built-in ones. Each is the text of its `ontology.yaml` and `app.yaml`, and `bindings.yaml`
-- when a source the live model reads already fills one of its types. Saving one checks it as installing it would, and
-- installing it is a change to the model like any other, reviewed and published in Build's Changes. Only someone who
-- may manage apps saves one, and `created_by` is who saved it last.
CREATE TABLE IF NOT EXISTS sepia.custom_apps (
    id text PRIMARY KEY,
    name text,
    ontology_yaml text,
    app_yaml text,
    bindings_yaml text,
    created_by text,
    updated_at timestamptz DEFAULT now()
);
