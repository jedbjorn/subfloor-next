"""Work from before the update that retired the output and benchmarks folders
(migration 0187). Goes with `outputs::older` in the server."""
import contextlib


@contextlib.contextmanager
def under_way(h):
    """What starts in here counts as begun before that update, for good."""
    at = h.sql("SELECT installed_on FROM _sqlx_migrations WHERE version=187")
    start = h.sql("SELECT clock_timestamp()")
    h.sql("UPDATE _sqlx_migrations SET installed_on=now()+interval '1 day' WHERE version=187")
    try:
        yield
    finally:
        h.sql(f"UPDATE runs SET created_at=timestamptz '{at}'-interval '1 minute' WHERE created_at>='{start}';"
              f"UPDATE _sqlx_migrations SET installed_on='{at}' WHERE version=187")
