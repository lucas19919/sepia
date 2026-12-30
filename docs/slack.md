# Slack

Sepia in Slack does five things:

- **Notify.** Each linked person gets a direct message when work is assigned to them or to a team they're in, when work
  they own is near due (or one daily digest instead, if they choose), and when a decision waits for them. A mention,
  a watch that fires and work past its due time come as each person chose in Settings, under Notifications: here, by
  email or only in Sepia, at once or in a daily digest. A
  decision comes as its decision view: what changes, before and after, what it sends where, its reason with each number
  it cites and where that was read, and what it bears on.
- **The queue.** `/sepia queue`, or a direct message saying `queue`, shows what waits on the person's choice, the most
  pressing first, with alike decisions as one batch. Each has an Open button that brings it up in Slack.
- **Approve and act.** The messages have buttons: Take it, Mark waiting, Approve or Decline with an optional note, and
  for a batch, Approve all or Decline all, each decided on its own. What came in after the message isn't decided with it.
- **Ask.** `/sepia QUESTION`, a direct message to the app, or a mention of it asks the copilot.
- **Answer an agent.** An agent that needs to know something asks the person by direct message, about one piece of
  its work. They answer in the message's box and press Send answer, or reply in its thread. The answer goes on that
  work as theirs, matched by the message it answers, never by who seems to have sent it, and the agent carries on.

Everything shown in Slack is read through the guard at the linked person's own clearance, capped at the workspace's
ceiling, the same as in the app. So nobody sees anything in Slack that they couldn't read in Sepia, and nothing above
the ceiling is posted, even to someone cleared for it. Answers and notices only ever go to that person, as a direct
message, unless a shared channel is set up for them (below). When someone mentions the app in a channel, the answer
still comes to them privately. A Slack user who isn't linked gets nothing but how to link. Nothing from the data
becomes markup in Slack: a mention, a link or an address in a record's value, such as `evil.example`, is shown as text,
with a zero-width space where Slack would otherwise make it a link.

## Setting up the Slack app

Someone who may manage sets Slack up in Sepia: **Settings**, then **Channels**, then the Slack tile. Its sheet has two
steps, and then what to choose.

1. **Create it in Slack** opens Slack with Sepia's app already described (a manifest): the `/sepia` command, the bot
   events `app_mention` and `message.im`, interactivity, the Messages Tab, and Socket Mode, with the bot scopes
   `app_mentions:read`, `channels:read`, `chat:write`, `commands`, `im:history`, `im:read`, `im:write`, `users:read`
   and `users:read.email`. Pick the workspace and install it.
2. **Paste from Slack**: the **Bot User OAuth Token** (`xoxb-…`, under OAuth & Permissions) and an **app-level token**
   with `connections:write` (`xapp-…`, under Basic Information, App-Level Tokens). Check sends them to Slack and shows
   what Sepia found: the workspace and the bot's name. Both are sealed in Sepia under `SEPIA_SECRETS_KEY`, as Build's
   Connect seals a source's login, and never shown again.
3. Then: the workspace's **ceiling**, the highest level and the compartments that may be posted to Slack (what's
   posted leaves Sepia for Slack's servers, so Slack isn't set up without one); the channels to post in, found from the
   token; whether people may approve in Slack; and how many people were found by email. **Turn on Slack** keeps it.

Slack talks to Sepia over **Socket Mode**: a connection Sepia opens from where it runs, so Sepia needs no public address
and works on a laptop. `sepia-engine http` keeps the connection open, takes each event, command and button press
from it, and answers Slack in its acknowledgement. The connection's address must be on Slack's own hosts.

People found by email (a Slack member whose email is a person's address in Sepia) aren't linked: each is asked to
confirm, as below, so nobody is linked to an account by someone else. Turning Slack off from its sheet deletes its
sealed tokens. Each person's link stays, so turning it on again finds them.

A token can still come from an environment variable instead, such as `SEPIA_KEY_SLACK_BOT_TOKEN`. Sepia only reads
variables whose names start with `SEPIA_KEY_`, and a variable that's set wins over a token pasted in the sheet. An
older setup that names a signing secret's variable and gets requests at Sepia's address keeps working:

```json
POST /api/slack
{ "do": "set_config", "slack": { "bot_token_env": "SEPIA_KEY_SLACK_BOT_TOKEN", "signing_secret_env": "SEPIA_KEY_SLACK_SIGNING_SECRET",
  "app_url": "https://sepia.example.com", "team": "T012AB3CD",
  "ceiling": { "level": "internal", "compartments": ["procurement"] } } }
```

with Event Subscriptions at `https://sepia.example.com/api/slack/events`, Interactivity at `/api/slack/interactivity`
and `/sepia` at `/api/slack/commands`. `near_due_hours` (default 24) says when work counts as near due. `digest_hour`
(default 7, in UTC) says when the day's digest goes out.

The tokens only go to Slack's own API, `https://slack.com/api`, and `api_url` can't name anywhere else. A local
address, such as the tests' fake of Slack, works only where `SEPIA_ALLOW_LOCAL_SERVICES=1` is set where Sepia runs.
Both rules are checked when a token is read, too, so settings saved before them send nothing anywhere else.

Notices go out from `sepia-engine http`, about every 20 seconds, or from `sepia-engine slack MODEL_DIR` on its own.
Nothing is posted until Slack is set up, and the first round starts from then, so setting it up doesn't post the past.

## Shared channels

Sepia can also post to a channel that several people read, such as a team's. Someone who may manage adds it in
Slack's sheet in Settings, Chat and email, which posts each one ticked under the workspace's ceiling with its decisions, or with `{ "do": "set_channel", "channel": { "id": "C012AB3CD", "name": "#buyers",
"ceiling": { "level": "internal", "compartments": ["procurement"] }, "team": "buyers", "decisions": true } }`. Invite the
app to the channel too.

- What's posted there is read as the channel itself, at its own ceiling, never above the workspace's. So everyone in it
  sees the same, and nothing above that ceiling is posted, even if someone there is cleared for it. On the record its
  reads are `slack:CHANNEL`, through Slack.
- With a team, it gets that team's new work. With `decisions`, it gets each decision waiting, as the channel may read it.
- Anyone linked who presses a button there acts as themselves, capped at the workspace's ceiling, under the same rules
  as anywhere: nobody approves their own proposal, and someone who can't read it can't decide it. The message is then
  shown again as the channel reads it, and what came of the press goes to them alone, by direct message.
- `remove_channel` stops it, and stops anything already queued for it.

## Linking people

Each person links their own Slack account. In Sepia, they open Settings, Notifications, where Slack is under Linked accounts, choose **Generate code**, and send
`/sepia link CODE` in Slack, or message the app `link CODE`. A code lasts 15 minutes and works once.

Someone who may manage can ask for a person's link, by their Slack member id (in Slack: the person's profile, then
More, then Copy member ID). It links nothing: the person sees who asked and for which account, and confirms it by
making a code and sending it from that account, as above. So nobody can link someone else to an account they hold and
press buttons as them. Linking with a code, a code that doesn't work, asking, unlinking, and a press from someone who
isn't linked are all on the audit log, with who did it. Unlinking stops everything at once: a message already queued
for someone who isn't linked any more, or who can no longer read what it shows, isn't sent.

Each request Slack sends is taken once. One sent again within its five minutes is refused (`sepia.slack_requests`).

## Approving from Slack

This is **off** unless the firm turns it on (in Slack's sheet, "People may approve and decline in Slack"). While
it's off, a decision's message has a **Decide in Sepia** button, and pressing an older Approve button decides nothing.

When it's on, Approve and Decline run as the linked person, with the note typed beside them. All the usual rules hold:
nobody approves their own proposal, one done on their behalf, or one by an agent that works for them. Every button
press is an ordinary call, audited like any other, with `through = 'slack'` on its line in `sepia.audit`.

## Sending once

Every message is a row in `sepia.slack_messages`, keyed by what it's about, such as `assigned-EVENT-PERSON`,
`approval-RUN-PERSON` or `approval-RUN-to-CHANNEL`. It keeps the clearance it was read at, and is only posted if its
person, or its channel, may still be shown it at the ceilings as they are when it goes. So a notice found in two rounds, or a request Slack sends again, is posted once. A post that may
have gone out, because no answer came back or Sepia stopped part way, becomes `unknown` and is never posted again.
Settings show how many there are. Each post also carries its key in Slack's message metadata.

## Left open

- A rule's work routed to an agent, or to nobody, isn't posted anywhere, and a channel gets only its team's new work
  and decisions, not work near due or late.
- A thread reply doesn't continue a copilot conversation: each question starts a new one, linked from the answer.
- A post that may have gone out (`unknown`) isn't yet checked against Slack's history. It's left for a person.
