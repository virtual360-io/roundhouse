CREATE TABLE entries (id INTEGER PRIMARY KEY, title TEXT NOT NULL, subtitle TEXT, published BOOLEAN NOT NULL, rank INTEGER NOT NULL);
INSERT INTO entries VALUES (7, 'draft', NULL, 0, 0), (8, 'post', 'sub', 1, 2);
