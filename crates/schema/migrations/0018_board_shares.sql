-- A board's shares join every other kind's in `sepia.shares`, with kind `board`, so boards are shared one way with
-- lists and investigations. A board may be shared so it can be changed, so a share says whether it may be, which no
-- other kind uses. Every share a board had in `sepia.dashboard_shares` is copied, once, so who may see and change each
-- board stays exactly as it was. `sepia.dashboard_shares` stays, since a migration only adds, but nothing reads it now.
ALTER TABLE sepia.shares ADD COLUMN IF NOT EXISTS can_edit boolean NOT NULL DEFAULT false;
INSERT INTO sepia.shares (kind, item, person, team_id, shared_by, can_edit)
SELECT 'board', s.dashboard_id, s.person, s.team_id, d.owner, s.can_edit
FROM sepia.dashboard_shares s
JOIN sepia.dashboards d ON d.id = s.dashboard_id
WHERE NOT EXISTS (
    SELECT 1 FROM sepia.shares x
    WHERE x.kind = 'board' AND x.item = s.dashboard_id
      AND COALESCE(x.person, '') = COALESCE(s.person, '') AND COALESCE(x.team_id, '') = COALESCE(s.team_id, '')
)
ORDER BY s.id;
