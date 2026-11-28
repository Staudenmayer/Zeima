CREATE SEQUENCE "public"."sync_epoch_seq" INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 START WITH 1 CACHE 1;--> statement-breakpoint
CREATE TABLE "sync_epoch" (
	"scope" text PRIMARY KEY NOT NULL,
	"epoch" bigint NOT NULL
);
--> statement-breakpoint
CREATE TABLE "sync_epoch_pending" (
	"txid" bigint NOT NULL,
	"scope" text NOT NULL,
	CONSTRAINT "sync_epoch_pending_txid_scope_pk" PRIMARY KEY("txid","scope")
);
--> statement-breakpoint
-- Owner only: requests reach the epochs only through `sync_epoch_of` below, and bump them only through the triggers.
REVOKE ALL ON "sync_epoch", "sync_epoch_pending" FROM zeima_app;--> statement-breakpoint
ALTER TABLE "sync_epoch" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
ALTER TABLE "sync_epoch_pending" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
-- A pull reads the roles of the caller's organizations in its own transaction, after the epochs.
GRANT SELECT ON "org_role" TO zeima_app;--> statement-breakpoint
ALTER TABLE "org_role" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
CREATE POLICY org_role_read ON "org_role" FOR SELECT TO zeima_app USING (org_id = ANY (app_org_ids()));--> statement-breakpoint
-- Remembers that these scopes change with this transaction. They are bumped when it commits.
CREATE FUNCTION sync_epoch_mark(scopes text[]) RETURNS void
  LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
  INSERT INTO public.sync_epoch_pending (txid, scope)
  SELECT pg_current_xact_id()::text::bigint, s FROM unnest(scopes) AS s WHERE s IS NOT NULL
  ON CONFLICT DO NOTHING
$$;--> statement-breakpoint
-- Runs at the commit (deferred): takes everything the transaction marked and bumps it in one statement, in the order of
-- the scopes, so two committing transactions cannot deadlock on these rows. Every bump draws a new number, so an epoch
-- that was read before can never come back; readers compare for inequality, never for order.
CREATE FUNCTION sync_epoch_flush() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
BEGIN
  WITH mine AS (
    DELETE FROM public.sync_epoch_pending WHERE txid = pg_current_xact_id()::text::bigint RETURNING scope
  )
  INSERT INTO public.sync_epoch (scope, epoch)
  SELECT scope, nextval('public.sync_epoch_seq') FROM mine ORDER BY scope
  ON CONFLICT (scope) DO UPDATE SET epoch = excluded.epoch;
  RETURN NULL;
END $$;--> statement-breakpoint
CREATE CONSTRAINT TRIGGER sync_epoch_flush AFTER INSERT ON sync_epoch_pending
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION sync_epoch_flush();--> statement-breakpoint
-- Joining, leaving and another role change what the person sees. Where departments have rules about what managers see,
-- joining and leaving also change what others see of the person (the strictest applies to someone who has left).
CREATE FUNCTION sync_epoch_member() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
DECLARE
  changed public.kc_org_member;
BEGIN
  IF TG_OP = 'DELETE' THEN
    changed := OLD;
  ELSE
    changed := NEW;
  END IF;
  PERFORM public.sync_epoch_mark(ARRAY['u:' || changed.user_id]);
  IF TG_OP <> 'UPDATE' AND EXISTS (
    SELECT 1 FROM public.sync_row s JOIN public.workspace w ON w.id = s.workspace_id
     WHERE w.org_id = changed.org_id AND s.table_name = 'org_policy' AND (s.fields -> 'groupPath' ->> 'v') IS NOT NULL
       AND public.sync_policy_key(s.fields, s.deleted) IS NOT NULL
  ) THEN
    PERFORM public.sync_epoch_mark(ARRAY['o:' || changed.org_id]);
  END IF;
  RETURN NULL;
END $$;--> statement-breakpoint
CREATE TRIGGER sync_epoch_member AFTER INSERT OR DELETE ON kc_org_member
  FOR EACH ROW EXECUTE FUNCTION sync_epoch_member();--> statement-breakpoint
-- A check against Keycloak writes every member again; only another role counts.
CREATE TRIGGER sync_epoch_member_role AFTER UPDATE ON kc_org_member
  FOR EACH ROW WHEN (OLD.role IS DISTINCT FROM NEW.role) EXECUTE FUNCTION sync_epoch_member();--> statement-breakpoint
-- Departments decide whose rows a department-wide right reaches: that changes for the person who moved and for
-- everybody else in the department. A department with its own rules also changes what anybody sees of that person.
CREATE FUNCTION sync_epoch_department(department uuid, person uuid) RETURNS void
  LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
  SELECT public.sync_epoch_mark(
    ARRAY['u:' || person]
    || ARRAY(SELECT 'u:' || m.user_id FROM public.kc_group_member m WHERE m.group_id = department)
    || ARRAY(
      SELECT 'o:' || g.org_id FROM public.kc_group g
       WHERE g.id = department AND EXISTS (
         SELECT 1 FROM public.sync_row s JOIN public.workspace w ON w.id = s.workspace_id
          WHERE w.org_id = g.org_id AND s.table_name = 'org_policy'
            AND '/orgs/' || g.org_id || '/groups/' || (s.fields -> 'groupPath' ->> 'v') = g.path)))
$$;--> statement-breakpoint
CREATE FUNCTION sync_epoch_group_member() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
BEGIN
  IF TG_OP <> 'INSERT' THEN
    PERFORM public.sync_epoch_department(OLD.group_id, OLD.user_id);
  END IF;
  IF TG_OP <> 'DELETE' THEN
    PERFORM public.sync_epoch_department(NEW.group_id, NEW.user_id);
  END IF;
  RETURN NULL;
END $$;--> statement-breakpoint
CREATE TRIGGER sync_epoch_group_member AFTER INSERT OR UPDATE OR DELETE ON kc_group_member
  FOR EACH ROW EXECUTE FUNCTION sync_epoch_group_member();--> statement-breakpoint
-- Triggers of these tables, and of the roles: the whole organization pulls again.
CREATE FUNCTION sync_epoch_org() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
BEGIN
  PERFORM public.sync_epoch_mark(ARRAY['o:' || CASE WHEN TG_OP = 'DELETE' THEN OLD.org_id ELSE NEW.org_id END]);
  RETURN NULL;
END $$;--> statement-breakpoint
CREATE TRIGGER sync_epoch_group_delete AFTER DELETE ON kc_group
  FOR EACH ROW EXECUTE FUNCTION sync_epoch_org();--> statement-breakpoint
CREATE TRIGGER sync_epoch_group_move AFTER UPDATE ON kc_group
  FOR EACH ROW WHEN (OLD.path IS DISTINCT FROM NEW.path OR OLD.org_id IS DISTINCT FROM NEW.org_id) EXECUTE FUNCTION sync_epoch_org();--> statement-breakpoint
-- A new role of the organization's own is normally held by nobody yet; the first change of a built-in role (a row with
-- a key) is, and so is a row that arrives after people were given its name.
CREATE FUNCTION sync_epoch_role_added() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
BEGIN
  IF NEW.key IS NOT NULL OR EXISTS (SELECT 1 FROM public.kc_org_member m WHERE m.org_id = NEW.org_id AND m.role = NEW.id::text) THEN
    PERFORM public.sync_epoch_mark(ARRAY['o:' || NEW.org_id]);
  END IF;
  RETURN NULL;
END $$;--> statement-breakpoint
CREATE TRIGGER sync_epoch_role_insert AFTER INSERT ON org_role
  FOR EACH ROW EXECUTE FUNCTION sync_epoch_role_added();--> statement-breakpoint
CREATE TRIGGER sync_epoch_role_update AFTER UPDATE ON org_role
  FOR EACH ROW WHEN (OLD.permissions IS DISTINCT FROM NEW.permissions OR OLD.key IS DISTINCT FROM NEW.key) EXECUTE FUNCTION sync_epoch_org();--> statement-breakpoint
CREATE TRIGGER sync_epoch_role_delete AFTER DELETE ON org_role
  FOR EACH ROW EXECUTE FUNCTION sync_epoch_org();--> statement-breakpoint
-- The part of an organization's rule that decides what others see (NULL: nothing). A deleted rule counts no more unless
-- a field was written after the deletion. Keep in step with `visibleToCaller` (modules/sync/orgrules.ts).
CREATE FUNCTION sync_policy_key(fields jsonb, deleted text) RETURNS jsonb
  LANGUAGE sql IMMUTABLE SET search_path = pg_catalog, public, pg_temp
  AS $$
  SELECT CASE
    WHEN coalesce(fields -> 'managerVisibility' ->> 'v', 'full') <> 'full'
     AND (deleted IS NULL OR EXISTS (SELECT 1 FROM jsonb_each(fields) f WHERE (f.value ->> 'h') COLLATE "C" > deleted COLLATE "C"))
    THEN jsonb_build_array(fields -> 'groupPath' -> 'v', fields -> 'managerVisibility' -> 'v') END
$$;--> statement-breakpoint
-- The people a row names as those who see it and what hangs on it: the manager and members of a members-only project,
-- the organizer and the invited of a meeting. NULL: the row restricts nothing to named people.
CREATE FUNCTION sync_named_people(table_name text, fields jsonb) RETURNS text[]
  LANGUAGE sql IMMUTABLE SET search_path = pg_catalog, public, pg_temp
  AS $$
  SELECT CASE
    WHEN table_name = 'meeting' OR (table_name = 'project' AND fields -> 'visibility' ->> 'v' = 'members') THEN ARRAY(
      SELECT p FROM (
        SELECT fields -> CASE table_name WHEN 'project' THEN 'managerId' ELSE 'userId' END ->> 'v' AS p
        UNION
        SELECT jsonb_array_elements_text(CASE WHEN jsonb_typeof(x.list) = 'array' THEN x.list ELSE '[]'::jsonb END)
          FROM (SELECT fields -> CASE table_name WHEN 'project' THEN 'memberIds' ELSE 'attendeeIds' END -> 'v' AS list) x
      ) named WHERE length(p) <= 64)
  END
$$;--> statement-breakpoint
-- Who is bumped is as narrow as the change allows: any member can change who is invited to a meeting of theirs, and a
-- project's manager its members, so those touch only the people added or taken out. The whole organization is bumped
-- only for what takes a right most members do not have (a rule, a tag moved, a project created) or what the API limits
-- (a project's visibility switched by its manager).
CREATE FUNCTION sync_epoch_row() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
DECLARE
  before text[];
  after text[];
  everybody boolean := false;
BEGIN
  IF NEW.table_name = 'org_policy' THEN
    everybody := CASE WHEN TG_OP = 'UPDATE' THEN public.sync_policy_key(OLD.fields, OLD.deleted) END
      IS DISTINCT FROM public.sync_policy_key(NEW.fields, NEW.deleted);
  ELSIF NEW.table_name = 'tag' THEN
    everybody := OLD.fields -> 'projectId' -> 'v' IS DISTINCT FROM NEW.fields -> 'projectId' -> 'v';
  ELSE
    after := public.sync_named_people(NEW.table_name, NEW.fields);
    IF TG_OP = 'INSERT' THEN
      -- A members-only project whose tags are there already: they were everybody's until now.
      everybody := after IS NOT NULL AND EXISTS (
        SELECT 1 FROM public.sync_row t
         WHERE t.workspace_id = NEW.workspace_id AND t.table_name = 'tag' AND lower(t.fields -> 'projectId' ->> 'v') = NEW.row_id::text);
    ELSE
      before := public.sync_named_people(OLD.table_name, OLD.fields);
      IF NEW.table_name = 'project' AND (before IS NULL) <> (after IS NULL) THEN
        everybody := true;
      ELSIF before IS NOT NULL AND after IS NOT NULL THEN
        -- Only members of the organization: the lists are the client's text, and each scope is a row that stays.
        PERFORM public.sync_epoch_mark(ARRAY(
          SELECT 'u:' || m.user_id FROM public.workspace w JOIN public.kc_org_member m ON m.org_id = w.org_id
           WHERE w.id = NEW.workspace_id AND m.user_id::text IN (
             (SELECT unnest(before) EXCEPT SELECT unnest(after))
             UNION
             (SELECT unnest(after) EXCEPT SELECT unnest(before)))));
      END IF;
    END IF;
  END IF;
  IF everybody THEN
    PERFORM public.sync_epoch_mark(ARRAY(SELECT 'o:' || w.org_id FROM public.workspace w WHERE w.id = NEW.workspace_id AND w.org_id IS NOT NULL));
  END IF;
  RETURN NULL;
END $$;--> statement-breakpoint
-- Only rows of organization workspaces mark anybody. A new rule or members-only project can hide something at once; a new tag or meeting changes
-- nothing about rows that are there.
CREATE TRIGGER sync_epoch_row_insert AFTER INSERT ON sync_row
  FOR EACH ROW WHEN (NEW.table_name IN ('org_policy', 'project')) EXECUTE FUNCTION sync_epoch_row();--> statement-breakpoint
-- Numbering the rows (a change of `seq` alone) never counts.
CREATE TRIGGER sync_epoch_row_update AFTER UPDATE ON sync_row
  FOR EACH ROW WHEN (NEW.table_name IN ('project', 'tag', 'meeting', 'org_policy') AND (OLD.fields IS DISTINCT FROM NEW.fields OR OLD.deleted IS DISTINCT FROM NEW.deleted))
  EXECUTE FUNCTION sync_epoch_row();--> statement-breakpoint
-- The caller's own epoch and those of the organizations they are a member of now; 0 where nothing changed yet.
CREATE FUNCTION sync_epoch_of() RETURNS TABLE (scope text, epoch bigint)
  LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
  SELECT s.scope, coalesce(e.epoch, 0)
    FROM (SELECT 'u:' || public.app_user_id() AS scope WHERE public.app_user_id() IS NOT NULL
          UNION ALL
          SELECT 'o:' || m.org_id FROM public.kc_org_member m WHERE m.user_id = public.app_user_id()) s
    LEFT JOIN public.sync_epoch e ON e.scope = s.scope
   ORDER BY s.scope
$$;--> statement-breakpoint
REVOKE ALL ON FUNCTION sync_epoch_mark(text[]), sync_epoch_flush(), sync_epoch_member(), sync_epoch_department(uuid, uuid), sync_epoch_group_member(), sync_epoch_org(), sync_epoch_role_added(), sync_epoch_row(), sync_epoch_of() FROM PUBLIC;--> statement-breakpoint
GRANT EXECUTE ON FUNCTION sync_epoch_of() TO zeima_app;
