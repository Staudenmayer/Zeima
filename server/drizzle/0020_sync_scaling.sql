CREATE TABLE "replica_heartbeat" (
	"id" uuid PRIMARY KEY NOT NULL,
	"seen_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE TABLE "sync_usage" (
	"workspace_id" uuid PRIMARY KEY NOT NULL,
	"rows" bigint DEFAULT 0 NOT NULL,
	"bytes" bigint DEFAULT 0 NOT NULL
);
--> statement-breakpoint
ALTER TABLE "sync_usage" ADD CONSTRAINT "sync_usage_workspace_id_workspace_id_fk" FOREIGN KEY ("workspace_id") REFERENCES "public"."workspace"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "sync_row_workspace_seq" ON "sync_row" USING btree ("workspace_id","seq");--> statement-breakpoint
CREATE INDEX "sync_row_unstamped" ON "sync_row" USING btree ("workspace_id") WHERE "sync_row"."seq" = 0;--> statement-breakpoint
-- Owner only, like the other cluster tables: requests reach the usage only through `sync_usage_of` below.
REVOKE ALL ON "sync_usage", "replica_heartbeat" FROM zeima_app;--> statement-breakpoint
ALTER TABLE "sync_usage" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
ALTER TABLE "replica_heartbeat" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
-- Keeps `sync_usage` equal to the rows and bytes of `sync_row`, whoever writes (any release, the API or a job).
-- Bytes are pg_column_size of the STORED value. The new transition table holds values as they were handed to the
-- statement, before compression or TOAST, so new sizes are looked up in the table (by primary key); the old
-- transition table holds the stored form already. A workspace that is being deleted gets no new counter row.
CREATE FUNCTION sync_usage_count() RETURNS trigger
  LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
BEGIN
  IF TG_OP = 'INSERT' THEN
    INSERT INTO public.sync_usage AS u (workspace_id, rows, bytes)
    SELECT d.workspace_id, count(*), coalesce(sum(d.size), 0)
      FROM (SELECT n.workspace_id,
                   (SELECT pg_column_size(s.fields) FROM public.sync_row s
                     WHERE s.workspace_id = n.workspace_id AND s.table_name = n.table_name AND s.row_id = n.row_id) AS size
              FROM new_rows n) d
     WHERE EXISTS (SELECT 1 FROM public.workspace w WHERE w.id = d.workspace_id)
     GROUP BY d.workspace_id ORDER BY d.workspace_id
    ON CONFLICT (workspace_id) DO UPDATE SET rows = u.rows + excluded.rows, bytes = u.bytes + excluded.bytes;
  ELSIF TG_OP = 'UPDATE' THEN
    INSERT INTO public.sync_usage AS u (workspace_id, rows, bytes)
    SELECT d.workspace_id, sum(d.n), coalesce(sum(d.size), 0)
      FROM (SELECT n.workspace_id, 1 AS n,
                   (SELECT pg_column_size(s.fields) FROM public.sync_row s
                     WHERE s.workspace_id = n.workspace_id AND s.table_name = n.table_name AND s.row_id = n.row_id) AS size
              FROM new_rows n
            UNION ALL
            SELECT o.workspace_id, -1, -pg_column_size(o.fields) FROM old_rows o) d
     WHERE EXISTS (SELECT 1 FROM public.workspace w WHERE w.id = d.workspace_id)
     GROUP BY d.workspace_id
    -- Numbering the rows (a change of `seq` alone) leaves the counter untouched.
    HAVING sum(d.n) <> 0 OR coalesce(sum(d.size), 0) <> 0
     ORDER BY d.workspace_id
    ON CONFLICT (workspace_id) DO UPDATE SET rows = u.rows + excluded.rows, bytes = u.bytes + excluded.bytes;
  ELSE
    -- Update only: never creates a row, so it cannot fail while the workspace itself is being deleted.
    UPDATE public.sync_usage u SET rows = u.rows - d.n, bytes = u.bytes - d.size
      FROM (SELECT o.workspace_id, count(*) AS n, coalesce(sum(pg_column_size(o.fields)), 0) AS size
              FROM old_rows o GROUP BY o.workspace_id) d
     WHERE u.workspace_id = d.workspace_id;
  END IF;
  RETURN NULL;
END $$;--> statement-breakpoint
REVOKE ALL ON FUNCTION sync_usage_count() FROM PUBLIC;--> statement-breakpoint
CREATE TRIGGER sync_usage_insert AFTER INSERT ON sync_row
  REFERENCING NEW TABLE AS new_rows FOR EACH STATEMENT EXECUTE FUNCTION sync_usage_count();--> statement-breakpoint
CREATE TRIGGER sync_usage_update AFTER UPDATE ON sync_row
  REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows FOR EACH STATEMENT EXECUTE FUNCTION sync_usage_count();--> statement-breakpoint
CREATE TRIGGER sync_usage_delete AFTER DELETE ON sync_row
  REFERENCING OLD TABLE AS old_rows FOR EACH STATEMENT EXECUTE FUNCTION sync_usage_count();--> statement-breakpoint
-- The counter of one workspace, for requests. It runs as the owner, so it repeats the rule of the policy
-- `workspace_access` (0001_rls.sql): nothing comes back for a workspace the caller cannot see.
CREATE FUNCTION sync_usage_of(ws uuid) RETURNS TABLE (rows bigint, bytes bigint)
  LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public, pg_temp
  AS $$
  SELECT u.rows, u.bytes FROM public.sync_usage u JOIN public.workspace w ON w.id = u.workspace_id
   WHERE u.workspace_id = ws AND (w.owner_id = public.app_user_id() OR w.org_id = ANY (public.app_org_ids()))
$$;--> statement-breakpoint
REVOKE ALL ON FUNCTION sync_usage_of(uuid) FROM PUBLIC;--> statement-breakpoint
GRANT EXECUTE ON FUNCTION sync_usage_of(uuid) TO zeima_app;--> statement-breakpoint
-- What is there already. In the same transaction as the triggers, whose creation holds writers off until the commit.
INSERT INTO sync_usage (workspace_id, rows, bytes)
SELECT workspace_id, count(*), coalesce(sum(pg_column_size(fields)), 0) FROM sync_row GROUP BY workspace_id
ON CONFLICT (workspace_id) DO UPDATE SET rows = excluded.rows, bytes = excluded.bytes;
