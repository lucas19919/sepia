-- The firm's directory (product.md, P37, PR 99): people and groups an identity provider keeps here over SCIM 2.0, the
-- groups a person brought at their last sign-in, and what each group maps to in Settings' Access.
--
-- A person provisioned over SCIM is an ordinary account in `sepia.actors`, named by `external_id`, which is the
-- `userName` the provider gives and what a sign-in with that provider is matched on. `directory_people` keeps only
-- what SCIM adds to it: the provider's own id for them and the names and addresses it sent. Deleting a person over SCIM
-- disables the account and takes these rows away; the account itself stays, for the audit log.
CREATE TABLE IF NOT EXISTS sepia.directory_people (
    actor_id text PRIMARY KEY REFERENCES sepia.actors (id),
    idp_id text,
    display_name text,
    given_name text,
    family_name text,
    emails jsonb NOT NULL DEFAULT '[]'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    modified_at timestamptz NOT NULL DEFAULT now()
);

-- A group the provider keeps here. `id` is Sepia's, given when it's made; `idp_id` is the provider's own (SCIM's
-- `externalId`, such as Entra's object id, which its sign-in token's `groups` claim carries).
CREATE TABLE IF NOT EXISTS sepia.directory_groups (
    id text PRIMARY KEY,
    display_name text NOT NULL,
    idp_id text,
    created_at timestamptz NOT NULL DEFAULT now(),
    modified_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS sepia.directory_members (
    group_id text NOT NULL REFERENCES sepia.directory_groups (id) ON DELETE CASCADE,
    actor_id text NOT NULL REFERENCES sepia.actors (id),
    PRIMARY KEY (group_id, actor_id)
);
CREATE INDEX IF NOT EXISTS directory_members_by_person ON sepia.directory_members (actor_id);

-- The groups a person's last sign-in with the identity provider named, from its token's `groups` claim.
CREATE TABLE IF NOT EXISTS sepia.sign_in_groups (
    actor_id text PRIMARY KEY REFERENCES sepia.actors (id),
    groups text[] NOT NULL DEFAULT '{}',
    seen_at timestamptz NOT NULL DEFAULT now()
);

-- What a group gives, set in Settings' Access: a role, and the most a member is cleared for. `group_name` is matched to
-- a group's name, its provider id, or a value in a sign-in's `groups` claim. Once any group is mapped, a person the
-- provider keeps is cleared for exactly what their mapped groups give together, and an unmapped group gives nothing.
CREATE TABLE IF NOT EXISTS sepia.group_mappings (
    group_name text PRIMARY KEY,
    role text,
    level text NOT NULL,
    compartments text[] NOT NULL DEFAULT '{}',
    made_by text NOT NULL,
    made_at timestamptz NOT NULL DEFAULT now()
);
