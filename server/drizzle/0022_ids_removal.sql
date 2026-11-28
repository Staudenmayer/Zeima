CREATE TABLE "kc_org_removed" (
	"org_id" uuid NOT NULL,
	"user_id" uuid NOT NULL,
	CONSTRAINT "kc_org_removed_org_id_user_id_pk" PRIMARY KEY("org_id","user_id")
);
--> statement-breakpoint
ALTER TABLE "kc_org_member" ADD COLUMN "joined_at" bigint;--> statement-breakpoint
ALTER TABLE "kc_org_removed" ADD CONSTRAINT "kc_org_removed_org_id_organization_id_fk" FOREIGN KEY ("org_id") REFERENCES "public"."organization"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "sync_row_open" ON "sync_row" USING btree ("workspace_id",lower("fields" -> 'userId' ->> 'v')) WHERE "sync_row"."table_name" IN ('time_entry', 'pause') AND (CASE WHEN "sync_row"."fields" ? 'span' THEN "sync_row"."fields" -> 'span' -> 'v' ->> 'endAt' ELSE "sync_row"."fields" -> 'endAt' ->> 'v' END) IS NULL;--> statement-breakpoint
-- Owner only.
REVOKE ALL ON "kc_org_removed" FROM zeima_app;--> statement-breakpoint
ALTER TABLE "kc_org_removed" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
-- Every removal is noted, however it happens. (When the organization itself is deleted, its row is gone already.)
CREATE FUNCTION kc_org_member_removed() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
BEGIN
  INSERT INTO public.kc_org_removed (org_id, user_id)
  SELECT OLD.org_id, OLD.user_id FROM public.organization o WHERE o.id = OLD.org_id
  ON CONFLICT DO NOTHING;
  RETURN NULL;
END $$;--> statement-breakpoint
CREATE TRIGGER kc_org_member_removed AFTER DELETE ON kc_org_member
  FOR EACH ROW EXECUTE FUNCTION kc_org_member_removed();--> statement-breakpoint
-- A person who was removed before and comes back gets the time of it. A check against Keycloak that writes a member
-- again conflicts and only updates the role, so the time stays. Existing and first-time members have none.
CREATE FUNCTION kc_org_member_rejoined() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
BEGIN
  IF EXISTS (SELECT 1 FROM public.kc_org_removed r WHERE r.org_id = NEW.org_id AND r.user_id = NEW.user_id) THEN
    NEW.joined_at := (extract(epoch FROM clock_timestamp()) * 1000)::bigint;
  END IF;
  RETURN NEW;
END $$;--> statement-breakpoint
CREATE TRIGGER kc_org_member_rejoined BEFORE INSERT ON kc_org_member
  FOR EACH ROW EXECUTE FUNCTION kc_org_member_rejoined();--> statement-breakpoint
-- Organization workspaces gave one id to the work settings (and country selection, start date, built-in absence type) of
-- different people and workspaces. Ids now name the workspace and the person (src/sync/ids.ts). Every row moves to
-- the id its own fields give, with a new sequence number; absences follow their types. Only a row whose fields do not
-- say what it is about goes. Personal workspaces keep their ids. (No typed table holds a copy of these rows; the usage
-- counters follow by their triggers.) Apps pull everything again.
--
-- A version 5 UUID in the namespace of sync ids. PostgreSQL has no SHA-1 of its own and extensions may not be
-- available, so it is spelled out here; gone with the session.
CREATE FUNCTION pg_temp.zeima_sync_id(name text) RETURNS uuid
  LANGUAGE plpgsql IMMUTABLE STRICT
  AS $$
DECLARE
  message bytea := '\x5a65696d612d73796e632d6964730001'::bytea || convert_to(name, 'UTF8');
  bits bigint;
  h bigint[] := ARRAY[1732584193, 4023233417, 2562383102, 271733878, 3285377520];
  w bigint[];
  a bigint; b bigint; c bigint; d bigint; e bigint; f bigint; k bigint; x bigint; t bigint;
  at int;
  hex text;
BEGIN
  bits := length(message) * 8;
  message := message || '\x80'::bytea;
  message := message || decode(repeat('00', (56 - length(message) % 64 + 64) % 64), 'hex') || int8send(bits);
  FOR chunk IN 0 .. length(message) / 64 - 1 LOOP
    w := ARRAY[]::bigint[];
    FOR i IN 0 .. 79 LOOP
      IF i < 16 THEN
        at := chunk * 64 + i * 4;
        x := (get_byte(message, at)::bigint << 24) | (get_byte(message, at + 1) << 16) | (get_byte(message, at + 2) << 8) | get_byte(message, at + 3);
      ELSE
        x := w[i - 2] # w[i - 7] # w[i - 13] # w[i - 15];
        x := ((x << 1) | (x >> 31)) & 4294967295;
      END IF;
      w := w || x;
    END LOOP;
    a := h[1]; b := h[2]; c := h[3]; d := h[4]; e := h[5];
    FOR i IN 0 .. 79 LOOP
      IF i < 20 THEN f := (b & c) | ((4294967295 # b) & d); k := 1518500249;
      ELSIF i < 40 THEN f := b # c # d; k := 1859775393;
      ELSIF i < 60 THEN f := (b & c) | (b & d) | (c & d); k := 2400959708;
      ELSE f := b # c # d; k := 3395469782;
      END IF;
      t := ((((a << 5) | (a >> 27)) & 4294967295) + f + e + k + w[i + 1]) & 4294967295;
      e := d; d := c; c := ((b << 30) | (b >> 2)) & 4294967295; b := a; a := t;
    END LOOP;
    h := ARRAY[(h[1] + a) & 4294967295, (h[2] + b) & 4294967295, (h[3] + c) & 4294967295, (h[4] + d) & 4294967295, (h[5] + e) & 4294967295];
  END LOOP;
  hex := lpad(to_hex(h[1]), 8, '0') || lpad(to_hex(h[2]), 8, '0') || lpad(to_hex(h[3]), 8, '0') || lpad(to_hex(h[4]), 8, '0');
  -- Version 5, and the variant.
  hex := overlay(hex placing '5' from 13 for 1);
  hex := overlay(hex placing substr('89ab', (strpos('0123456789abcdef', substr(hex, 17, 1)) - 1) % 4 + 1, 1) from 17 for 1);
  RETURN hex::uuid;
END $$;--> statement-breakpoint
-- Where each row goes (`orgRowId` in src/sync/ids.ts). No new id: the fields do not say whose or which it is.
CREATE TEMP TABLE zeima_move ON COMMIT DROP AS
SELECT r.workspace_id, r.table_name, r.row_id AS old_id,
       CASE
         WHEN r.table_name = 'absence_type' THEN pg_temp.zeima_sync_id('absence_type:ws=' || r.workspace_id || ':user=org:key=' || r.key)
         WHEN r.table_name = 'jurisdiction_selection' THEN pg_temp.zeima_sync_id('jurisdiction_selection:ws=' || r.workspace_id || ':user=' || coalesce(r.person, 'org'))
         WHEN r.table_name = 'work_settings' THEN pg_temp.zeima_sync_id('work_settings:ws=' || r.workspace_id || ':user=' || r.person)
         ELSE pg_temp.zeima_sync_id('work_schedule:ws=' || r.workspace_id || ':user=' || r.person || ':validFrom=' || r.valid_from)
       END AS new_id
  FROM (SELECT s.workspace_id, s.table_name, s.row_id,
               CASE WHEN jsonb_typeof(s.fields #> '{userId,v}') = 'string' THEN lower(nullif(s.fields #>> '{userId,v}', '')) END AS person,
               CASE WHEN jsonb_typeof(s.fields #> '{validFrom,v}') = 'string' THEN nullif(s.fields #>> '{validFrom,v}', '') END AS valid_from,
               CASE WHEN jsonb_typeof(s.fields #> '{key,v}') = 'string' THEN nullif(s.fields #>> '{key,v}', '') END AS key
          FROM sync_row s JOIN workspace w ON w.id = s.workspace_id AND w.kind = 'org'
         WHERE s.table_name IN ('work_settings', 'work_schedule', 'jurisdiction_selection', 'absence_type')) r
 -- A custom absence type has no key and keeps its id.
 WHERE r.table_name <> 'absence_type' OR r.key IS NOT NULL;--> statement-breakpoint
-- The rows under their new ids. Several that mean the same become one, each field with its newest write.
CREATE TEMP TABLE zeima_moved ON COMMIT DROP AS
WITH source AS (
  SELECT m.workspace_id, m.table_name, m.new_id, m.old_id, s.fields, s.deleted
    FROM zeima_move m JOIN sync_row s ON s.workspace_id = m.workspace_id AND s.table_name = m.table_name AND s.row_id = m.old_id
   WHERE m.new_id IS NOT NULL
), newest AS (
  SELECT DISTINCT ON (s.workspace_id, s.table_name, s.new_id, f.key) s.workspace_id, s.table_name, s.new_id, f.key, f.value
    FROM source s, jsonb_each(s.fields) f
   ORDER BY s.workspace_id, s.table_name, s.new_id, f.key, (f.value ->> 'h') COLLATE "C" DESC NULLS LAST, s.old_id
)
SELECT r.workspace_id, r.table_name, r.new_id,
       coalesce((SELECT jsonb_object_agg(n.key, n.value) FROM newest n
                  WHERE n.workspace_id = r.workspace_id AND n.table_name = r.table_name AND n.new_id = r.new_id), '{}'::jsonb) AS fields,
       max(r.deleted COLLATE "C") AS deleted
  FROM source r
 GROUP BY r.workspace_id, r.table_name, r.new_id;--> statement-breakpoint
DELETE FROM sync_row s USING zeima_move m
 WHERE s.workspace_id = m.workspace_id AND s.table_name = m.table_name AND s.row_id = m.old_id;--> statement-breakpoint
-- Unnumbered (0) until the end of this migration.
INSERT INTO sync_row (workspace_id, table_name, row_id, fields, deleted, seq)
SELECT workspace_id, table_name, new_id, fields, deleted, 0 FROM zeima_moved;--> statement-breakpoint
-- Absences point at the new ids of their types: of the ones that moved, and of the built-in ones' old shared ids even
-- where the type itself never reached the workspace. The stamp stays; apps take the value the server shows.
WITH pointer AS (
  SELECT workspace_id, old_id, new_id FROM zeima_move WHERE table_name = 'absence_type'
  UNION
  SELECT w.id, pg_temp.zeima_sync_id('absence_type:key=' || k), pg_temp.zeima_sync_id('absence_type:ws=' || w.id || ':user=org:key=' || k)
    FROM workspace w, unnest(ARRAY['vacation', 'sick', 'comp_time', 'training', 'other']) k
   WHERE w.kind = 'org'
     AND NOT EXISTS (SELECT 1 FROM zeima_move m WHERE m.workspace_id = w.id AND m.old_id = pg_temp.zeima_sync_id('absence_type:key=' || k) AND m.table_name = 'absence_type')
)
UPDATE sync_row s SET fields = jsonb_set(s.fields, '{typeId,v}', to_jsonb(p.new_id::text)), seq = 0
  FROM pointer p
 WHERE s.workspace_id = p.workspace_id AND s.table_name = 'absence' AND lower(s.fields #>> '{typeId,v}') = p.old_id::text;--> statement-breakpoint
-- Numbered under the push lock, held to the commit (db/locks.ts); types before the absences that point at them.
SELECT pg_advisory_xact_lock(7240002);--> statement-breakpoint
WITH ordered AS MATERIALIZED (
  SELECT ctid AS at FROM sync_row WHERE seq = 0
   ORDER BY (table_name = 'absence'), workspace_id, table_name, row_id
), numbered AS MATERIALIZED (
  SELECT at, nextval('sync_seq') AS seq FROM ordered
)
UPDATE sync_row s SET seq = n.seq FROM numbered n WHERE s.ctid = n.at;--> statement-breakpoint
DROP FUNCTION pg_temp.zeima_sync_id(text);--> statement-breakpoint
INSERT INTO sync_epoch (scope, epoch)
SELECT 'o:' || org_id, nextval('sync_epoch_seq') FROM workspace WHERE kind = 'org' ORDER BY 1
ON CONFLICT (scope) DO UPDATE SET epoch = excluded.epoch;
