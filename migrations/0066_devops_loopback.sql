-- Whether the owner sent a DevOps request from the server itself. Changes the
-- app allows only on a loopback connection follow the request that asked.
ALTER TABLE ops_requests ADD COLUMN loopback boolean NOT NULL DEFAULT false;
