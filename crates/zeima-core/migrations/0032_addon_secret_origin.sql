-- Secrets the person typed for an add-on's `secret` settings (name `setting:<key>`): the address they are saved
-- for (scheme://host:port). NULL for other keychain entries. The secret itself is only in the keychain.

ALTER TABLE addon_secret ADD COLUMN origin TEXT NULL;
