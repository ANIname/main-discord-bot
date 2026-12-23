-- Postgres на Pi. Баланс и журнал меняются ТОЛЬКО вместе, в одной транзакции.
CREATE TABLE luck_players (
  user_id        BIGINT PRIMARY KEY,
  points         BIGINT NOT NULL DEFAULT 0 CHECK (points >= 0),
  xp             BIGINT NOT NULL DEFAULT 0,
  plays          INT NOT NULL DEFAULT 0,
  wins           INT NOT NULL DEFAULT 0,
  win_streak     INT NOT NULL DEFAULT 0,
  loss_streak    INT NOT NULL DEFAULT 0,
  best_win       INT NOT NULL DEFAULT 0,
  worst_loss     INT NOT NULL DEFAULT 0,
  last_played_at TIMESTAMPTZ
);
CREATE TABLE luck_tx (
  id              BIGSERIAL PRIMARY KEY,
  user_id         BIGINT NOT NULL REFERENCES luck_players,
  idem_key        TEXT NOT NULL UNIQUE,          -- id взаимодействия Discord
  delta_requested BIGINT NOT NULL,
  delta_applied   BIGINT NOT NULL,
  story           TEXT NOT NULL,
  from_model      BOOLEAN NOT NULL,
  at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- reserve_play: UPDATE luck_players SET last_played_at = now()
--   WHERE user_id = $1 AND (last_played_at IS NULL OR last_played_at <= now() - interval '30 seconds') RETURNING *;
--   0 строк = кулдаун (строку игрока перед этим INSERT ... ON CONFLICT DO NOTHING).
-- apply: BEGIN; INSERT INTO luck_tx ... ON CONFLICT (idem_key) DO NOTHING RETURNING id;
--   если вставилось: UPDATE luck_players SET points = GREATEST(points + $delta, 0), xp = xp + abs($delta), ... ; COMMIT.
-- Инвариант-проверка по крону: SELECT p.user_id FROM luck_players p JOIN luck_tx t USING(user_id)
--   GROUP BY p.user_id, p.points HAVING p.points <> SUM(t.delta_applied);  -- должно быть пусто
