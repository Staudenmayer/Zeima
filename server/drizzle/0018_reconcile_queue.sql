CREATE TABLE "job_lease" (
	"name" text PRIMARY KEY NOT NULL,
	"holder" text NOT NULL,
	"until" timestamp with time zone NOT NULL,
	"last_run" timestamp with time zone
);
--> statement-breakpoint
CREATE TABLE "logout_pending" (
	"user_id" uuid PRIMARY KEY NOT NULL,
	"attempts" integer DEFAULT 0 NOT NULL,
	"not_before" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE TABLE "reconcile_request" (
	"org_id" uuid PRIMARY KEY NOT NULL,
	"requested_at" timestamp with time zone DEFAULT now() NOT NULL,
	"not_before" timestamp with time zone DEFAULT now() NOT NULL,
	"claimed_by" text,
	"claimed_until" timestamp with time zone,
	"dirty" boolean DEFAULT false NOT NULL,
	"attempts" integer DEFAULT 0 NOT NULL,
	"last_error" text
);
--> statement-breakpoint
ALTER TABLE "logout_pending" ADD CONSTRAINT "logout_pending_user_id_kc_user_id_fk" FOREIGN KEY ("user_id") REFERENCES "public"."kc_user"("id") ON DELETE cascade ON UPDATE no action;--> statement-breakpoint
-- Owner only, like the presence tables: the API decides who may ask for a check; the restricted role gets nothing.
REVOKE ALL ON "job_lease", "reconcile_request", "logout_pending" FROM zeima_app;--> statement-breakpoint
ALTER TABLE "job_lease" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
ALTER TABLE "reconcile_request" ENABLE ROW LEVEL SECURITY;--> statement-breakpoint
ALTER TABLE "logout_pending" ENABLE ROW LEVEL SECURITY;
