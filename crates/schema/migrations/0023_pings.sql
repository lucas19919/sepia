-- Pings (product.md, C2): an agent's questions to a person, and the notices each person chose to get, where and how
-- often.
--
-- A question is an agent asking one person about one piece of its work (`item_id`). `text` is what its model wrote,
-- with each number as Sepia read it, and `facts` says where each came from. `names` are the records it names, each one
-- the person could read when it was asked, and checked again, with every fact, each time it's read. `draft_saw_values`
-- says the text quotes values Sepia read. `place` is where it was asked: a channel's carrier, such as slack, or sepia,
-- for someone linked to none. The answer is the person's own words, kept at the clearance they answered at, and goes
-- on the work it answers as theirs.
CREATE TABLE IF NOT EXISTS sepia.questions (
    id bigserial PRIMARY KEY,
    item_id bigint NOT NULL REFERENCES sepia.work_items (id),
    agent text NOT NULL,
    person text NOT NULL,
    text text NOT NULL,
    facts jsonb NOT NULL DEFAULT '[]',
    names text[] NOT NULL DEFAULT '{}',
    draft_saw_values boolean NOT NULL DEFAULT false,
    session_id bigint,
    state text NOT NULL DEFAULT 'asked' CHECK (state IN ('asked', 'answered', 'withdrawn')),
    asked_at timestamptz NOT NULL DEFAULT now(),
    place text,
    delivered_at timestamptz,
    answer text,
    answer_level integer,
    answer_compartments text[],
    answered_through text,
    answered_at timestamptz
);
CREATE INDEX IF NOT EXISTS questions_person ON sepia.questions (person, state);
CREATE INDEX IF NOT EXISTS questions_item ON sepia.questions (item_id);

-- Where each person wants each kind of notice, and how often: a mention, a watch firing, and a decision waiting past
-- its due time. `place` is channel (whichever chat they're linked to), email, or sepia (only in Sepia). `often` is now
-- or digest, once a day. Only the person sets their own. With no row, it's their channel at once if they're linked to
-- one, and otherwise only in Sepia.
CREATE TABLE IF NOT EXISTS sepia.ping_choices (
    person text NOT NULL REFERENCES sepia.actors (id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('mention', 'watch', 'past_due')),
    place text NOT NULL CHECK (place IN ('channel', 'email', 'sepia')),
    often text NOT NULL CHECK (often IN ('now', 'digest')),
    set_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (person, kind)
);

-- Each notice found for a person, once, by its key. One sent at once is `sent`, with the key of the message it went
-- out as. One waiting for the day's digest is `pending` until the digest takes it (`digested`), or finds it can't be
-- shown any more (`dropped`). A notice about something the person can't read, at the place it would go, is never
-- written here, so nothing counts it.
CREATE TABLE IF NOT EXISTS sepia.pings (
    id bigserial PRIMARY KEY,
    key text NOT NULL UNIQUE,
    person text NOT NULL,
    kind text NOT NULL,
    place text NOT NULL,
    often text NOT NULL,
    object text,
    item_id bigint,
    comment_id bigint,
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'sent', 'digested', 'dropped')),
    message_key text,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX IF NOT EXISTS pings_pending ON sepia.pings (person, place) WHERE state = 'pending';
