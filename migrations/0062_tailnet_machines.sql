-- Every remote machine is a tailnet device reached by its tailnet name.
-- A `vm` machine was a libvirt domain reached through a private address, so
-- it becomes a Tailscale device with no address: it stays unavailable until
-- the owner enters its tailnet name. The same happens to a Tailscale machine
-- saved with an address outside the tailnet. Its runner alias and project
-- settings stay; every project using it sees a new environment revision.
-- A machine request's kind (vm or tailscale) only describes what is asked for.
WITH cleared AS (
    UPDATE dev_machines SET kind='tailscale',address='',revision=revision+1,
        observation=NULL,checked_at=NULL
    WHERE kind='vm' OR (kind='tailscale' AND address<>'' AND NOT (
        address ~ '^100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.[0-9]{1,3}\.[0-9]{1,3}$'
        OR lower(address) LIKE 'fd7a:115c:a1e0:%'
        OR (address ~ '^[A-Za-z0-9][A-Za-z0-9_-]*$' AND address ~ '[A-Za-z]' AND lower(address)<>'localhost')
        OR (lower(address) ~ '^[a-z0-9][a-z0-9_-]*(\.[a-z0-9][a-z0-9_-]*)*\.ts\.net$')))
    RETURNING id
)
UPDATE projects SET environment_revision=environment_revision+1
WHERE machine_id IN (SELECT id FROM cleared);

ALTER TABLE dev_machines DROP CONSTRAINT dev_machines_kind_check;
ALTER TABLE dev_machines ADD CONSTRAINT dev_machines_kind_check CHECK (kind IN ('local','tailscale'));
