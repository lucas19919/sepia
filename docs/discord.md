# Discord

Sepia in Discord does what it does in [Slack](slack.md), on the same channel shape: the same messages, read as the same
people, under the same ceilings, with buttons that do the same things. Only how a message looks and how it gets there
are Discord's own.

- **Notify.** Each linked person gets a direct message when work is assigned to them or to a team they're in, when work
  they own is near due (or one daily digest instead, if they choose), and when a decision waits for them, as its
  decision view: what changes, before and after, what it sends where, its reason with each number it cites and where
  that was read. A mention, a watch that fires and work past its due time come as each person chose in Settings, under
  Notifications.
- **The queue.** `/sepia queue` shows what waits on the person's choice, the most pressing first, with alike decisions
  as one batch. Each has a numbered Open button that brings it up in Discord.
- **Approve and act.** The messages have buttons: Take it, Mark waiting, Approve or Decline, and for a batch, Approve
  all or Decline all, each decided on its own. Discord has no place to type inside a message, so Approve and Decline
  open a box for an optional note first, and the decision is made when the box is sent.
- **Ask.** `/sepia QUESTION` asks the copilot. The answer comes as a direct message.
- **Answer an agent.** An agent that needs to know something asks the person by direct message, about one piece of its
  work. They press Send answer and type it in the box, or reply to the message. The answer goes on that work as theirs,
  matched by the message it answers, never by who seems to have sent it, and the agent carries on.

Everything shown in Discord is read through the guard at the linked person's own clearance, capped at the server's
ceiling, the same as in the app. So nobody sees anything in Discord that they couldn't read in Sepia, and nothing above
the ceiling is posted, even to someone cleared for it. A Discord user who isn't linked gets nothing but how to link,
shown to them alone. Every message Sepia posts says it mentions nobody, and everything from the data in it is escaped,
so nothing there can become a link, a mention or a heading.

## Setting up the Discord application

Someone who may manage sets Discord up in Sepia: **Settings**, then **Channels**, then the Discord tile. Its sheet has
three steps, and then what to choose.

1. **Create it in Discord** opens the Developer Portal. Choose **New Application**; under **Bot**, make sure it has a
   bot user and **Reset Token** to copy its token. It needs no privileged intents.
2. **Paste from Discord**: the bot token. Check signs in as the bot and shows its name. The token is sealed in Sepia
   under `SEPIA_SECRETS_KEY`, as Build's Connect seals a source's login, and never shown again.
3. **Add to a server** opens Discord's invite for the bot, with the scopes `bot` and `applications.commands` and the
   permissions to send messages, read history and use commands. Pick the server, then **Check again**: Sepia finds the
   server and its text channels.
4. Then: the server's **ceiling**, the highest level and the compartments that may be posted to Discord (what's posted
   leaves Sepia for Discord's servers, so Discord isn't set up without one); the channels to post in; and whether
   people may approve in Discord. **Turn on Discord** keeps it, and registers the `/sepia` command for the application.

Discord talks to Sepia over its **gateway**: a connection Sepia opens and keeps open from `sepia-engine http`, signed
in with the bot token, which brings each command, button and box to Sepia, answered at Discord's interaction callback.
So Sepia needs no public address and works on a laptop. Turning Discord off from its sheet deletes its sealed token.

A token can still come from an environment variable instead, such as `SEPIA_KEY_DISCORD_BOT_TOKEN`. Sepia only reads
variables whose names start with `SEPIA_KEY_`, and a variable that's set wins over a token pasted in the sheet. An older
setup that names the application's public key and gets interactions at
`https://sepia.example.com/api/discord/interactions` keeps working:

```json
POST /api/discord
{ "do": "set_config", "discord": { "bot_token_env": "SEPIA_KEY_DISCORD_BOT_TOKEN", "public_key_env": "SEPIA_KEY_DISCORD_PUBLIC_KEY",
  "app_url": "https://sepia.example.com", "guild": "1062347238790283264",
  "ceiling": { "level": "internal", "compartments": ["procurement"] } } }
```

`near_due_hours` (default 24) says when work counts as near due. `digest_hour` (default 7, in UTC) says when the day's
digest goes out.

The token only goes to Discord's own API, `https://discord.com/api/v10`, and its gateway, on Discord's own hosts;
`api_url` can't name anywhere else. A local address, such as the tests' fake, works only where
`SEPIA_ALLOW_LOCAL_SERVICES=1` is set where Sepia runs. Both rules are checked when the token is read, too, so settings
saved before them send nothing anywhere else.

Notices go out from `sepia-engine http`, about every 20 seconds, or from `sepia-engine slack MODEL_DIR` on its own,
which runs Discord's round too. Nothing is posted until Discord is set up, and the first round starts from then.

## Interactions, and why they can be trusted

Over the gateway, an interaction comes on the connection Sepia opened, signed in with the bot's own token. At the
interactions endpoint, Discord sends every button, command and box signed with the application's key: Ed25519
over the request's timestamp and then its body. Sepia checks the signature against the public key before it reads
anything, and turns away one whose timestamp is more than five minutes off. Discord sends each interaction once, so
Sepia keeps every interaction's id, and one sent again is refused, even with a good signature. Each refusal is in the
audit log as `discord.interaction`, refused, with why.

## Replies to a question

Sepia's gateway connection asks for no message content, so Discord doesn't send it what people write. So each round, for every question
still open that Sepia asked on Discord in the last 14 days, the bot reads the replies in the person's direct messages
with Sepia. The first reply to that very message, from the Discord user it was sent to, is their answer. Anyone else's
message, or one that doesn't reply to the question, is left alone. An answer can also be sent at once, with Send answer.

## Shared channels

Sepia can also post to a channel that several people read, such as a team's. Someone who may manage adds it in
Discord's sheet in Settings, Chat and email, which posts each one ticked under the server's ceiling with its decisions, or with `{ "do": "set_channel", "channel": { "id": "1062347238790283264", "name":
"#buyers", "ceiling": { "level": "internal", "compartments": ["procurement"] }, "team": "buyers", "decisions": true } }`.
With Developer Mode on in Discord, right-click a channel and choose Copy Channel ID.

- What's posted there is read as the channel itself, at its own ceiling, never above the server's. On the record its
  reads are `discord:CHANNEL`, through Discord.
- With a team, it gets that team's new work. With `decisions`, it gets each decision waiting, as the channel may read it.
- Anyone linked who presses a button there acts as themselves, capped at the server's ceiling, under the same rules as
  anywhere. The message is then shown again as the channel reads it, and what came of the press goes to them alone, by
  direct message.
- `remove_channel` stops it, and stops anything already queued for it.

## Linking people

Each person links their own Discord account. In Sepia, they open Settings, Notifications, where Discord is under Linked accounts, choose **Generate code**, and
send `/sepia link CODE` in Discord. A code lasts 15 minutes and works once. Someone who may manage can ask for a person's
link, by their Discord user id (with Developer Mode on, right-click the person and choose Copy User ID). It links
nothing until the person confirms it by making a code and sending it from that account, so nobody can link someone else
to an account they hold. Linking with a code, a code that doesn't work, asking, unlinking, and a press from someone who
isn't linked are all on the audit log, with who did it. Unlinking stops everything at once.

## Approving from Discord

This is **off** unless the firm turns it on (in Discord's sheet, "People may approve and decline in Discord"). While it's off,
a decision's message has a **Decide in Sepia** button, and pressing an older Approve button decides nothing. When it's
on, Approve and Decline run as the linked person, with the note from the box. Nobody approves their own proposal, one
done on their behalf, or one by an agent that works for them. Every press is an ordinary call, audited like any other,
with `through = 'discord'`.

## Sending once

Every message is a row in `sepia.discord_messages`, keyed by what it's about, as Slack's are, and keeps the clearance it
was read at. It's only posted if its person, or its channel, may still be shown it at the ceilings as they are when it
goes. A direct message goes to the person's own channel with the bot, which Discord opens first. Each new message
carries a nonce that Discord enforces, so a post it already took isn't taken twice, and a post that may have gone out,
because no answer came back or Sepia stopped part way, becomes `unknown` and is never posted again. Settings show how
many there are.

## Left open

- The `/sepia` command is registered by hand (step 5), not by Sepia.
- A reply is read in the round after it's written, so it can take up to 20 seconds to land. Send answer is at once.
- A batch whose key is longer than Discord's 100-character button id gets no Approve all button; it opens in Sepia.
- A post that may have gone out (`unknown`) isn't yet checked against the channel's history. It's left for a person.
