-- Mirror mode: remember the server's ID for each chosen Vibe.
--
-- `mirror_hosts.vibe_slugs` names the chosen Vibes by slug, and a slug changes
-- when anyone renames the Vibe on the server. This column maps each chosen slug
-- to the server's ID for that Vibe (a JSON object), which never changes, so the
-- choice can follow a rename. A slug whose ID is not known yet is not in it.

ALTER TABLE mirror_hosts ADD COLUMN vibe_ids TEXT NOT NULL DEFAULT '{}';
