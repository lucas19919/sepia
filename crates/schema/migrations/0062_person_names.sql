-- A person's name as people read it (product.md, P25, PR 130), such as "Ida Berg", beside the sign-in name Sepia
-- knows them by. It's asked of the first admin in setup and of each person invited as they accept, and each person
-- may change their own in Settings, and a manager anyone's. Empty until it's given: the sign-in name is shown instead.
-- A person a directory provisions over SCIM shows the name it sent (`directory_people.display_name`) until they give
-- their own. Only added.
ALTER TABLE sepia.actors ADD COLUMN IF NOT EXISTS display_name text;
