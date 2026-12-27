-- What each app was installed from. Only added.
--
-- An app's files as the change that installed or last updated it used them, by that change's name. An update compares
-- them with the live model, so it brings in what the app's new version changed and keeps what the firm changed itself.
CREATE TABLE IF NOT EXISTS sepia.app_files (
    change text NOT NULL,
    app text NOT NULL,
    files jsonb NOT NULL,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (change, app)
);

-- The apps installed before this have their files in `sepia.packs`, which still holds them as the version of Sepia that
-- installed them had them. One the workspace saved again since it was installed may not be what was installed, so it's
-- left out, and is updated by uninstalling and installing it again.
INSERT INTO sepia.app_files (change, app, files)
SELECT DISTINCT ON (a.app->>'change', p.id) a.app->>'change', p.id, p.files
FROM sepia.model_releases r
CROSS JOIN LATERAL jsonb_array_elements(CASE WHEN jsonb_typeof(r.review->'apps') = 'array' THEN r.review->'apps' ELSE '[]'::jsonb END) AS a(app)
JOIN sepia.packs p ON p.id = a.app->>'app'
WHERE a.app->>'change' IS NOT NULL AND (p.origin = 'builtin' OR p.updated_at <= r.published_at)
ON CONFLICT (change, app) DO NOTHING;
