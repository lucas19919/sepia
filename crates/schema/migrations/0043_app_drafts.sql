-- Apps drafted from what a person asks for (product.md, P17, PR 79). A model drafts an app's ontology.yaml and app.yaml
-- against the live model's schema, never its records, and Sepia checks the draft as installing it would, feeding the
-- checker's problems back for up to three tries. Each draft is kept with what it was asked, how far it got (`progress`:
-- the model read, the draft, and each try's problems), and its text, so the drawer shows it as it goes and Edit YAML
-- opens what was drafted. A draft installs nothing: reviewing it saves it as an app made here (`saved_as`) and starts
-- its install change (`change_name`), which is reviewed and published in Build's Changes.
CREATE TABLE IF NOT EXISTS sepia.app_drafts (
    id bigserial PRIMARY KEY,
    prompt text,
    link_to jsonb DEFAULT '[]'::jsonb,
    source_kind text,
    state text DEFAULT 'drafting',
    progress jsonb DEFAULT '{}'::jsonb,
    ontology_yaml text,
    app_yaml text,
    saved_as text,
    change_name text,
    created_by text,
    created_at timestamptz DEFAULT now(),
    updated_at timestamptz DEFAULT now()
);
