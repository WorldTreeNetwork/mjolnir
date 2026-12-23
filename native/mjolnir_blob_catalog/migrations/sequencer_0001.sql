-- mjolnir-blob-catalog sequencer schema version 1.
-- Created once by `Sequencer::provision`. This file is the authority: nothing
-- can rebuild it. Opening compares the stored schema with this text.

CREATE TABLE sequencer (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  ns BLOB NOT NULL CHECK (length(ns) = 32),
  -- Random, chosen at provisioning. Two journals of one namespace differ here.
  journal BLOB NOT NULL CHECK (length(journal) = 32),
  epoch INTEGER NOT NULL CHECK (epoch >= 0),
  entries INTEGER NOT NULL CHECK (entries >= 0),
  chain BLOB NOT NULL CHECK (length(chain) = 32)
) STRICT;

-- Insertion order, so that `sequencer.chain` covers the complete history.
CREATE TABLE entries (
  seq INTEGER PRIMARY KEY CHECK (seq >= 1),
  key TEXT NOT NULL UNIQUE,
  digest BLOB NOT NULL CHECK (length(digest) = 32),
  bytes BLOB NOT NULL
) STRICT;

CREATE TRIGGER entries_are_immutable BEFORE UPDATE ON entries
BEGIN SELECT RAISE(ABORT, 'entries are immutable'); END;

CREATE TRIGGER entries_are_permanent BEFORE DELETE ON entries
BEGIN SELECT RAISE(ABORT, 'entries are permanent'); END;

CREATE TRIGGER sequencer_never_goes_back BEFORE UPDATE ON sequencer
WHEN NEW.ns <> OLD.ns OR NEW.journal <> OLD.journal
  OR NEW.epoch < OLD.epoch OR NEW.entries < OLD.entries
BEGIN SELECT RAISE(ABORT, 'the sequencer never goes back'); END;

CREATE TRIGGER sequencer_is_permanent BEFORE DELETE ON sequencer
BEGIN SELECT RAISE(ABORT, 'the sequencer is permanent'); END;
