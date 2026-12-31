-- Copyright (c) 2026 Innovation Trigger B.V.
--
-- SPDX-License-Identifier: MIT

-- Crash reports become deletable by their sender (DELETE /v1/report/<id>).
-- Run once against a database created from the earlier schema.sql, BEFORE the
-- Worker that writes this column is deployed. A fresh database already has it.
ALTER TABLE reports ADD COLUMN delete_token_hash TEXT;
