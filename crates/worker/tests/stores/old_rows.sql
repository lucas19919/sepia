INSERT INTO sepia.actors (id, kind, level, token_hash) VALUES ('ana', 'person', 'internal', 'a'), ('ben', 'person', 'internal', 'b'), ('chaser', 'agent', 'internal', 'c');
INSERT INTO sepia.mail_people (person, address, digest, set_by) VALUES ('ana', 'Ana@firm.example', true, 'ben');
INSERT INTO sepia.languages (person, language) VALUES ('ana', 'de');
INSERT INTO sepia.chat_choices (person, carrier) VALUES ('ana', 'slack');
INSERT INTO sepia.visits (actor, began, latest, previous) VALUES ('ana', '2026-12-02', '2026-12-03', '2026-12-01');
INSERT INTO sepia.ping_choices (person, kind, place, often) VALUES ('ana', 'mention', 'email', 'now'), ('ana', 'watch', 'sepia', 'digest');
INSERT INTO sepia.mail_image_senders (person_id, sender) VALUES ('ana', 'shop@x.example');
INSERT INTO sepia.known_types (actor_id, type, discovered_in, last_used_in, uses) VALUES ('chaser', 'Invoice', 4, 5, 3);
INSERT INTO sepia.ai_endpoints (name, url, model, runs, highest_level) VALUES ('big', 'https://x', 'm', 'inside', 'internal');
INSERT INTO sepia.endpoint_prices (endpoint, input_per_million, output_per_million) VALUES ('big', 2, 8);
INSERT INTO sepia.job_tiers (job, endpoint_name) VALUES ('summary', 'big'), ('draft', 'big');
INSERT INTO sepia.read_marks (source, entity, column_name, high_water, reads_since_full) VALUES ('erp', 'dbo.orders', 'changed', '42', 3), ('erp', 'dbo.items', 'changed', '1', 0);
INSERT INTO sepia.sync_cursors (source, entity, track, cursor) VALUES ('erp', 'dbo.items', 'changed', '9');
INSERT INTO sepia.mail_inbox (system, validity, last_uid, read_at) VALUES ('post', 7, 120, now());

INSERT INTO sepia.email_messages (id, system, thread_type, thread_id, message_key, direction, sender, body, recipients, read_at) VALUES
    (10, 'post', 'Thread', 't1', '<1@x>', 'in', 'kim@x.example', 'Where is it?', '{ana@firm.example}', '2026-12-01');
INSERT INTO sepia.mail_replies (id, system, message_key, sender, body, state, level) VALUES (10, 'post', '<1@x>', 'kim@x.example', 'On its way', 'held', 1);
INSERT INTO sepia.mail_messages (id, key, person, address, system, kind, subject, body, state, message_id) VALUES (10, 'digest-1', 'ana', 'ana@firm.example', 'post', 'digest', 'Today', 'Three things', 'sent', '<n@x>');
INSERT INTO sepia.message_passages (message_id, part, char_start, char_end, words, about) VALUES (10, 0, 0, 12, to_tsvector('simple', 'where is it'), 'Order 7');

INSERT INTO sepia.slack_links (person, slack_team, slack_user, digest, linked_by) VALUES ('ana', 'T1', 'U1', true, 'ana'), ('ben', 'T2', 'U1', false, 'ben');
INSERT INTO sepia.discord_links (person, discord_user, linked_by) VALUES ('ana', 'D1', 'ana');
INSERT INTO sepia.teams_links (person, aad_object_id, teams_user, conversation, linked_by) VALUES ('ana', 'A1', '29:1', 'c1', 'ana');
INSERT INTO sepia.channel_link_requests (carrier, person, account, team, asked_by) VALUES ('slack', 'ana', 'U2', 'T1', 'ben');
INSERT INTO sepia.slack_messages (key, person, slack_user, kind, method, body, ts, state) VALUES ('question-1', 'ana', 'U1', 'question', 'chat.postMessage', '{"text": "Ok?"}', '17.1', 'sent');
INSERT INTO sepia.discord_messages (key, person, discord_user, kind, method, message_id, edits, at_channel, state) VALUES ('question-1', 'ana', 'D1', 'question', 'edit', 'm1', 'question-0', 'ch', 'sent');
INSERT INTO sepia.teams_messages (key, person, to_user, kind, method, activity, replaces, conversation, state) VALUES ('question-1', 'ana', 'A1', 'question', 'send', 'act1', 'question-0', 'c1', 'waiting');
INSERT INTO sepia.slack_codes (code_hash, person, ends_at) VALUES ('h', 'ben', now() + interval '5 minutes');
INSERT INTO sepia.teams_activities (key) VALUES ('seen');

INSERT INTO sepia.agents (id, task, handles) VALUES ('chaser', 'Chase', '{}');
INSERT INTO sepia.work_items (id, object, title, origin, made_by, level, compartments, flag_id) VALUES (7, 'Invoice/1', 'Late', 'rule', 'rule', 1, '{}', 3);
INSERT INTO sepia.agent_work (id, agent, object, reason, flag_id, item_id, state, finished_at) VALUES (7, 'chaser', 'Invoice/1', 'flag', 3, 7, 'done', now());
INSERT INTO sepia.sessions (id, actor_id, kind, state, compartments, level_cap, endpoint, work_id) VALUES (1, 'chaser', 'agent', 'answered', '{}', 1, 'big', 7);

INSERT INTO sepia.documents (id, source, filename, sha256, reply_id) VALUES ('d1', 'post', 'a.pdf', 'abc', 10);
INSERT INTO sepia.attachment_files (document_id, bytes) VALUES ('d1', '\x0102');
INSERT INTO sepia.document_chunks (document_id, chunk_index, page, text, about) VALUES ('d1', 0, 2, 'Pay in thirty days', 'Contract 9');
INSERT INTO sepia.file_reads (object_type, object_id, seen, state, attempts, problem) VALUES ('File', 'share:a/b.pdf', 5, 'failed', 2, 'Locked');
INSERT INTO sepia.scans (document_id, sha256, bytes, state) VALUES ('d1', 'abc', '\x03', 'waiting');
INSERT INTO sepia.filings (document_id, object_type, object_id, system, folder, name, created_by, state, path, filed_at) VALUES ('d1', 'Order', '7', 'drive', 'In', 'a.pdf', 'ana', 'filed', 'In/a.pdf', now());

INSERT INTO sepia.eval_runs (id, actor_id, endpoint, model, model_version, ok, pass_rate, passed, total) VALUES (4, 'ana', 'big', 'm', 'v1', true, 1, 1, 1);
INSERT INTO sepia.eval_cases (eval_run_id, object_type, question, passed, grounded, used_expected) VALUES (4, 'Order', 'How many?', true, true, true);
INSERT INTO sepia.eval_sets (id, agent, name, made_by, level_cap) VALUES (1, 'chaser', 'Set', 'ana', 1);
INSERT INTO sepia.eval_set_cases (id, set_id, decision_id, object_type, object_id, level, action, outcome) VALUES (1, 1, 1, 'Invoice', '1', 1, 'remind', 'approved');
INSERT INTO sepia.agent_eval_runs (id, set_id, agent, endpoint, model, model_version, run_by, level_cap, total, matched, skipped) VALUES (4, 1, 'chaser', 'big', 'm', 'v1', 'ana', 1, 3, 2, 1);
INSERT INTO sepia.agent_eval_results (run_id, case_id, matched, tokens) VALUES (4, 1, true, 90);

INSERT INTO sepia.dashboards (id, owner, title) VALUES (1, 'ana', 'Board');
INSERT INTO sepia.widgets (id, dashboard_id, kind, position, source, title) VALUES (1, 1, 'number', 0, '{}', 'Open');
INSERT INTO sepia.widget_cache (widget_id, viewer, about, stamp, result) VALUES (1, 'ana', '', 's', '1');
INSERT INTO sepia.widget_values (widget_id, viewer, day, value) VALUES (1, 'ana', '2026-12-01', '5');
INSERT INTO sepia.backup_settings (id, recipient, keep_daily, hour, started) VALUES (1, 'age1x', 9, 4, true) ON CONFLICT (id) DO UPDATE SET recipient = 'age1x', keep_daily = 9, hour = 4, started = true;
