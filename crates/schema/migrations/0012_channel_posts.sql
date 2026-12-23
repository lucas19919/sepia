-- A post to a shared channel, rather than to a person: the channel it was read for, at that channel's ceiling. It's
-- only posted if the channel is still set up and its ceiling still covers what the post was read at. Empty for a
-- direct message, which `person` says whom it was read for.
ALTER TABLE sepia.slack_messages ADD COLUMN IF NOT EXISTS channel text;
