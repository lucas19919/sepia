-- Which chat a person linked to more than one gets their notices and agents' questions in, as they chose it. With no
-- row, or one naming a chat they've since unlinked, it's the chat they linked last.
CREATE TABLE IF NOT EXISTS sepia.chat_choices (
    person text PRIMARY KEY REFERENCES sepia.actors (id) ON DELETE CASCADE,
    carrier text NOT NULL,
    set_at timestamptz NOT NULL DEFAULT now()
);
