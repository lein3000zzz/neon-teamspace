-- Requests a client names with a key of its own, its client_ref, so that sending one again,
-- as after an answer lost on the way, changes nothing more and answers as the first did. A
-- key is its caller's alone, and kept for a day from the first request. While a request
-- runs, its key holds no answer and turns others away until running_until, past which the
-- request counts as lost; once answered, it holds the answer.
CREATE TABLE client_refs (
    user_id       uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    client_ref    text        NOT NULL CHECK (char_length(client_ref) BETWEEN 1 AND 64),
    -- The SHA-256 of what was asked: the operation, what it names and its body.
    request       bytea       NOT NULL,
    -- The answer's status and JSON body, once given.
    status        smallint,
    response      bytea,
    created_at    timestamptz NOT NULL,
    expires_at    timestamptz NOT NULL,
    running_until timestamptz,
    PRIMARY KEY (user_id, client_ref),
    CHECK ((status IS NULL) = (response IS NULL)),
    CHECK ((status IS NULL) = (running_until IS NOT NULL))
);

-- The hourly cleanup deletes the keys past their day.
CREATE INDEX client_refs_expires ON client_refs (expires_at);
