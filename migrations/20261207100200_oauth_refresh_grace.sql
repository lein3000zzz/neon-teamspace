-- What a refresh token's exchange gave, for the same client sending the token again shortly
-- after, as when the answer was lost on the way: the access and refresh tokens it issued,
-- and the random seed their secrets were made from with the refresh token's own. The seed
-- alone, without the refresh token, makes nothing; the hourly cleanup forgets it once the
-- token may no longer be sent again.
ALTER TABLE oauth_tokens
    ADD COLUMN successor_access  uuid,
    ADD COLUMN successor_refresh uuid,
    ADD COLUMN successor_seed    bytea,
    ADD CONSTRAINT oauth_tokens_successors CHECK (
        (successor_access IS NULL) = (successor_refresh IS NULL)
        AND (successor_seed IS NULL OR successor_access IS NOT NULL)
    );
