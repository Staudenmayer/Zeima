CREATE TABLE "quota_counter" (
	"key" text NOT NULL,
	"window_start" timestamp with time zone NOT NULL,
	"used" bigint NOT NULL,
	CONSTRAINT "quota_counter_key_window_start_pk" PRIMARY KEY("key","window_start")
);
--> statement-breakpoint
-- Owner only, like the other cluster tables: the API charges the budgets itself; the restricted role gets nothing.
REVOKE ALL ON "quota_counter" FROM zeima_app;--> statement-breakpoint
ALTER TABLE "quota_counter" ENABLE ROW LEVEL SECURITY;
