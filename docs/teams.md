# Microsoft Teams

Teams is Sepia's second chat, on the same shape as [Slack](slack.md): what's posted, whom it's read as, the ceilings and
what a button does are the same. Teams only changes how a message looks (an Adaptive Card) and how it gets there (the
Bot Framework). Sepia in Teams does five things:

- **Notify.** Each linked person gets a message in their chat with Sepia when work is assigned to them or to a team
  they're in, when work they own is near due (or one daily digest instead, if they choose), and when a decision waits
  for them. A mention, a watch that fires and work past its due time come as each person chose in Settings, under
  Notifications: here, by email or only in Sepia, at once or in a daily digest. A decision comes as its decision view:
  what changes, before and after, what it sends where, its reason with each number it cites and where that was read,
  and what it bears on.
- **The queue.** Sending `queue` to Sepia shows what waits on the person's choice, the most pressing first, with alike
  decisions as one batch. Each has an Open button that brings it up in Teams.
- **Approve and act.** The cards have buttons: Take it, Mark waiting, Approve or Decline with an optional note, and for
  a batch, Approve all or Decline all, each decided on its own. What came in after the message isn't decided with it.
- **Ask.** A message to Sepia in its chat, or a mention of it in a channel, asks the copilot.
- **Answer an agent.** An agent that needs to know something asks the person in their chat with Sepia, about one piece
  of its work. They answer in the card's box and press Send answer, or reply to the card. The answer goes on that work
  as theirs, matched by the message it answers, never by who seems to have sent it, and the agent carries on.

Everything shown in Teams is read through the guard at the linked person's own clearance, capped at the tenant's
ceiling, the same as in the app. So nobody sees anything in Teams that they couldn't read in Sepia, and nothing above
the ceiling is posted, even to someone cleared for it. Answers and notices only ever go to that person, in their chat
with Sepia, unless a shared channel is set up for them (below). When someone mentions Sepia in a channel, the answer
still comes to them privately. A Teams user who isn't linked gets nothing but how to link.

## Setting up the bot

Teams sends each message to Sepia, so Sepia has to be reachable from the Bot Framework over HTTPS, at an address on the
internet. Below, `https://sepia.example.com` stands for it. Someone who may manage sets Teams up in Sepia:
**Settings**, then **Channels**, then the Microsoft Teams tile. Its sheet has four steps, and then what to choose.

1. **Sepia's address**: opened from that address, the sheet checks it at once. Opened on localhost, it says Teams can't
   reach localhost and asks for the public address, then checks Sepia answers there.
2. **Create it in Azure** opens the Azure portal to create an **Azure Bot**, single-tenant, in the firm's own tenant.
   Set its **messaging endpoint** to `https://sepia.example.com/api/teams/messages`, add the **Microsoft Teams**
   channel, and make a **client secret** on its app registration, under **Certificates & secrets**.
3. **Paste from Azure**: the firm's Microsoft domain (such as `acme.example`, from which Sepia finds the tenant), the
   bot's **app id**, and the client secret. Check signs in as the bot. The app id, tenant and secret are sealed in Sepia
   under `SEPIA_SECRETS_KEY`, as Build's Connect seals a source's login, and the secret is never shown again.
4. **Download Sepia for Teams**: a Teams app made for this bot and address, with the scopes `personal` (its chat with
   each person), `team` (channels) and `groupChat`. Upload it in Teams admin, under Manage apps, and install it for the
   people who'll use it, so Sepia can write to them first.
5. Then: the tenant's **ceiling**, the highest level and the compartments that may be posted to Teams (what's posted
   leaves Sepia for Microsoft's servers, so Teams isn't set up without one), and whether people may approve in Teams.
   **Turn on Teams** keeps it. Turning it off from its sheet deletes what was sealed for it.

The app id, tenant and secret can still come from environment variables instead, such as `SEPIA_KEY_TEAMS_APP_ID`,
`SEPIA_KEY_TEAMS_TENANT_ID` and `SEPIA_KEY_TEAMS_CLIENT_SECRET`, named in settings. Sepia only reads variables whose
names start with `SEPIA_KEY_`, never says a value in a message or an error, and a variable that's set wins over what
was pasted in the sheet. Through the API, as someone who may manage:

```json
POST /api/teams
{ "do": "set_config", "teams": { "app_id_env": "SEPIA_KEY_TEAMS_APP_ID", "tenant_env": "SEPIA_KEY_TEAMS_TENANT_ID",
  "client_secret_env": "SEPIA_KEY_TEAMS_CLIENT_SECRET", "app_url": "https://sepia.example.com",
  "ceiling": { "level": "internal", "compartments": ["procurement"] } } }
```

`near_due_hours` (default 24) says when work counts as near due. `digest_hour` (default 7, in UTC) says when the day's
digest goes out. `service_url` is the Bot Connector Sepia posts to (`https://smba.trafficmanager.net/teams`), and
`login_url` is Microsoft's sign-in (`https://login.microsoftonline.com`): neither can name another host, so the secret
and the token go nowhere else. The Bot Framework's OpenID metadata, which names the keys that sign what Teams sends, is
fixed at `https://login.botframework.com/v1/.well-known/openidconfiguration`, and its keys are only read from that
host. A local address, for the tests' fake, works for any of them only where `SEPIA_ALLOW_LOCAL_SERVICES=1` is set
where Sepia runs. These rules are checked when the secret is read and when an activity comes in, too, so settings saved
before them send nothing anywhere else, and an `openid_url` saved before them refuses every activity until it's
removed.

Notices go out from `sepia-engine http`, about every 20 seconds, or from `sepia-engine slack MODEL_DIR` on its own,
which posts Slack's and Teams' notices both. Nothing is posted until Teams is set up, and the first round starts from
then, so setting it up doesn't post the past. If Microsoft's sign-in refuses Sepia's app, nothing is posted or lost:
messages wait, and Settings say why.

## What Sepia checks

Every activity the Bot Framework sends to `/api/teams/messages` comes with a token, and nothing in it is read or done
until the token checks out, as the Bot Framework says a bot should check it:

- it's a JWT signed with RS256 by one of the Bot Framework's keys, which its OpenID metadata names (Sepia keeps them a
  day, and fetches them again sooner only for a key it hasn't seen, at most every five minutes), and the key is
  endorsed for Teams;
- it was issued by `https://api.botframework.com`, for this bot (its audience is the app id), and hasn't expired,
  allowing five minutes for clocks that differ;
- its `serviceurl` is the activity's own, so a token can't be moved onto another activity.

An activity that fails any of these gets 401 and is on the record as refused, with why. One that's signed rightly but
comes from another tenant, or from a Bot Framework channel other than Teams, is ignored and on the record too.

Sepia posts as its app, with a token from Microsoft's client-credentials flow, and only ever to the Bot Connector set
in settings, never to an address an activity gives.

## Shared channels

Sepia can also post to a channel that several people read, such as a team's. Someone who may manage adds it in
the API, with `{ "do": "set_channel", "channel": { "id":
"19:abc123@thread.tacv2", "name": "Buyers > General", "ceiling": { "level": "internal", "compartments":
["procurement"] }, "team": "buyers", "decisions": true } }`. A channel's id is in the link from its menu, **Get link to
channel**. Add the Teams app to that team too.

- What's posted there is read as the channel itself, at its own ceiling, never above the tenant's. So everyone in it
  sees the same, and nothing above that ceiling is posted, even if someone there is cleared for it. On the record its
  reads are `teams:CHANNEL`, through Teams.
- With a team, it gets that team's new work. With `decisions`, it gets each decision waiting, as the channel may read it.
- Anyone linked who presses a button there acts as themselves, capped at the tenant's ceiling, under the same rules as
  anywhere: nobody approves their own proposal, and someone who can't read it can't decide it. The card is then shown
  again as the channel reads it, and what came of the press goes to them alone, in their chat with Sepia. An agent's
  question is only ever answered from that chat, never from a channel.
- `remove_channel` stops it, and stops anything already queued for it.

## Linking people

A Teams user is known by their Azure AD object id. Each person links their own: in Sepia, they open Settings, Notifications, where
Microsoft Teams is under Linked accounts, choose **Generate code**, and send `link CODE` to Sepia in its chat in Teams. A code lasts 15 minutes
and works once. Linking this way also gives Sepia their chat.

Someone who may manage can ask for a person's link, by their object id (in Microsoft Entra: Users, the person, Object
ID). It links nothing until the person confirms it by making a code and sending it from that account, so nobody can
link someone else to an account they hold. Linking with a code, a code that doesn't work, asking, unlinking, and a press
from someone who isn't linked are all on the audit log, with who did it. Unlinking stops everything at once: a message
already queued for someone who isn't linked any more, or who can no longer read what it shows, isn't sent.

Each activity is taken once, by its conversation and id. One sent again is refused (`sepia.teams_activities`).

## Approving from Teams

This is **off** unless the firm turns it on (in Teams' sheet, "People may approve and decline in Teams"). While
it's off, a decision's card has a **Decide in Sepia** button, and pressing an older Approve button decides nothing.

When it's on, Approve and Decline run as the linked person, with the note typed in the card. All the usual rules hold:
nobody approves their own proposal, one done on their behalf, or one by an agent that works for them. Every button
press is an ordinary call, audited like any other, with `through = 'teams'` on its line in `sepia.audit`.

## Sending once

Every message is a row in `sepia.teams_messages`, keyed by what it's about, such as `assigned-EVENT-PERSON`,
`approval-RUN-PERSON` or `approval-RUN-to-CHANNEL`. It keeps the clearance it was read at, and is only posted if its
person, or its channel, may still be shown it at the ceilings as they are when it goes. So a notice found in two
rounds, or an activity Teams sends again, is posted once. A post that may have gone out, because no answer came back or
Teams answered with a server error, becomes `unknown` and is never posted again. Settings show how many there are.

## Left open

- The fake in `tests/fakes/teams.py` stands in for the Bot Framework's shape. Sepia hasn't been run against the real
  Teams yet: opening a chat by a person's object id, and finding the card a quoted reply answers, are as Microsoft
  documents them, and are checked only against the fake.
- A card is sent with `Action.Submit` buttons. An `Action.Execute` press, which Teams sends as an invoke, is taken too,
  but cards don't use it yet, so a card isn't refreshed for each person who sees it in a channel.
- A rule's work routed to an agent, or to nobody, isn't posted anywhere, and a channel gets only its team's new work
  and decisions, not work near due.
- A post that may have gone out (`unknown`) isn't yet checked against Teams' history. It's left for a person.
