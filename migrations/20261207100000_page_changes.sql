-- Which of a workspace's pages changed since a client last listed them. Each change to a
-- page, a row's values or a page's document records the transaction that made it. A
-- listing reads the oldest transaction still running as it starts and hands it out as its
-- cursor: whatever that listing could not see yet was made by that transaction or a later
-- one, so the next listing from the cursor finds it, however the transactions committed.

CREATE FUNCTION record_changed_xid() RETURNS trigger
    LANGUAGE plpgsql AS
$$
BEGIN
    NEW.changed_xid := pg_current_xact_id()::text::bigint;
    RETURN NEW;
END;
$$;

-- Its title, icon, cover, style, place, trash, text or anything else of its row. Unset for
-- the pages unchanged since this migration, which no cursor handed out after it reaches.
ALTER TABLE pages ADD COLUMN changed_xid bigint;

CREATE TRIGGER pages_changed_xid
    BEFORE INSERT OR UPDATE ON pages
    FOR EACH ROW
EXECUTE FUNCTION record_changed_xid();

-- A row's values.
ALTER TABLE database_rows ADD COLUMN changed_xid bigint;

CREATE TRIGGER database_rows_changed_xid
    BEFORE INSERT OR UPDATE ON database_rows
    FOR EACH ROW
EXECUTE FUNCTION record_changed_xid();

-- An update logged to a page's document. A snapshot that takes updates in changes its page's
-- row, which records the snapshot's transaction as the updates go.
ALTER TABLE page_updates ADD COLUMN logged_xid bigint;
ALTER TABLE page_updates ALTER COLUMN logged_xid SET DEFAULT pg_current_xact_id()::text::bigint;
