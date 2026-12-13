PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

DROP TABLE IF EXISTS uploads;
DROP TABLE IF EXISTS posts;
DROP TABLE IF EXISTS users;

CREATE TABLE users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  email TEXT NOT NULL UNIQUE,
  password_hash TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE posts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  published INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE uploads (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  filename TEXT NOT NULL,
  byte_size INTEGER NOT NULL,
  created_at TEXT NOT NULL
);

INSERT INTO users (id, email, password_hash, created_at) VALUES
  (1, 'bench@example.com',
   '66c76b446bcb3002f4bebe35b74f7f7d4a3245190777e84273f02123a310d995',
   '2026-01-01T00:00:00Z');

INSERT INTO posts (id, title, body, published, created_at, updated_at) VALUES
  (1, 'Fixture post 1', 'Body for fixture post 1.', 1, '2026-01-01T00:00:01Z', '2026-01-01T00:00:01Z'),
  (2, 'Fixture post 2', 'Body for fixture post 2.', 0, '2026-01-01T00:00:02Z', '2026-01-01T00:00:02Z'),
  (3, 'Fixture post 3', 'Body for fixture post 3.', 1, '2026-01-01T00:00:03Z', '2026-01-01T00:00:03Z'),
  (4, 'Fixture post 4', 'Body for fixture post 4.', 0, '2026-01-01T00:00:04Z', '2026-01-01T00:00:04Z'),
  (5, 'Fixture post 5', 'Body for fixture post 5.', 1, '2026-01-01T00:00:05Z', '2026-01-01T00:00:05Z'),
  (6, 'Fixture post 6', 'Body for fixture post 6.', 0, '2026-01-01T00:00:06Z', '2026-01-01T00:00:06Z'),
  (7, 'Fixture post 7', 'Body for fixture post 7.', 1, '2026-01-01T00:00:07Z', '2026-01-01T00:00:07Z'),
  (8, 'Fixture post 8', 'Body for fixture post 8.', 0, '2026-01-01T00:00:08Z', '2026-01-01T00:00:08Z'),
  (9, 'Fixture post 9', 'Body for fixture post 9.', 1, '2026-01-01T00:00:09Z', '2026-01-01T00:00:09Z'),
  (10, 'Fixture post 10', 'Body for fixture post 10.', 0, '2026-01-01T00:00:10Z', '2026-01-01T00:00:10Z'),
  (11, 'Fixture post 11', 'Body for fixture post 11.', 1, '2026-01-01T00:00:11Z', '2026-01-01T00:00:11Z'),
  (12, 'Fixture post 12', 'Body for fixture post 12.', 0, '2026-01-01T00:00:12Z', '2026-01-01T00:00:12Z'),
  (13, 'Fixture post 13', 'Body for fixture post 13.', 1, '2026-01-01T00:00:13Z', '2026-01-01T00:00:13Z'),
  (14, 'Fixture post 14', 'Body for fixture post 14.', 0, '2026-01-01T00:00:14Z', '2026-01-01T00:00:14Z'),
  (15, 'Fixture post 15', 'Body for fixture post 15.', 1, '2026-01-01T00:00:15Z', '2026-01-01T00:00:15Z'),
  (16, 'Fixture post 16', 'Body for fixture post 16.', 0, '2026-01-01T00:00:16Z', '2026-01-01T00:00:16Z'),
  (17, 'Fixture post 17', 'Body for fixture post 17.', 1, '2026-01-01T00:00:17Z', '2026-01-01T00:00:17Z'),
  (18, 'Fixture post 18', 'Body for fixture post 18.', 0, '2026-01-01T00:00:18Z', '2026-01-01T00:00:18Z'),
  (19, 'Fixture post 19', 'Body for fixture post 19.', 1, '2026-01-01T00:00:19Z', '2026-01-01T00:00:19Z'),
  (20, 'Fixture post 20', 'Body for fixture post 20.', 0, '2026-01-01T00:00:20Z', '2026-01-01T00:00:20Z');
