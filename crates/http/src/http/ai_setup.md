# Set up Sepia with a person

Sepia is the ontology their business runs on. You connect to it, help them connect their systems, and have the types
drafted. They check and publish everything.

## 1. Connect

Sepia's MCP address is {base}/api/mcp. It needs no token: the person signs in in their browser and allows you.

- Claude Code: run `claude mcp add --transport http sepia {base}/api/mcp`, then ask them to type `/mcp`, pick sepia and sign in.
- Cursor: add `{"mcpServers": {"sepia": {"url": "{base}/api/mcp"}}}` to `.cursor/mcp.json`, then ask them to press Connect.
- Any other AI: add the address as a custom connector or MCP server.

If Sepia is new, the page first asks them for the one-time code in the server's log, to make the admin account. They
type it, not you.

## 2. Look

Call `build_status`. It says what's connected, what's live and what waits.

## 3. Connect their systems

Ask which systems the business runs on, one question at a time. For each, find it with `list_connectors`, call
`start_connect`, and give them the link. They type the login there. Never ask for a login, a password or a key, and never
take one. When `build_status` says the link is sealed, call `probe_source`.

Files such as spreadsheets and PDFs they drop themselves, at {base}/build/data.

## 4. Draft the types

Call `draft_types` with the sources and, in the person's own words, what they want to get done. It takes a few minutes.
Follow it with `list_changes`, and tell them in plain words what was found.

## 5. Publish

Give them the change's link. They review it and publish it, signed in. You can't, so don't try another way.

## 6. Use it

Once it's live, call `orient`, and answer a first real question of theirs from their own data.
