title: Databases
order: 10
summary: Connect to and work with PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis and RabbitMQ.

# Databases

The Data view (⌥⌘4). PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis and RabbitMQ.

![The Connect to server form](img/database.png)

## Connecting

Add a connection with its host, port, user and password (for SQLite, the file). Passwords are kept in the macOS Keychain, Windows' Credential Manager or your Linux desktop's keyring. Connect through an SSH tunnel, make a connection read-only (it asks before anything that writes), and give it a colour, which shows as a dot on its tabs.

A SQLite file (`.db`, `.sqlite`, `.sqlite3`, `.db3`) opens from the explorer or ⌘P: a double click or Enter connects to it and shows its tables.

## Tables

- Browse a table, edit cells, open a long value in the cell viewer.
- Copy rows as INSERT, CSV, Markdown or JSON; import CSV or JSON.
- Change a table's structure, make new tables, see an ER diagram, compare two tables or schemas.

## Queries

Write SQL in a query tab and run it. `:name` parameters ask for their value. The format shortcut lays the SQL out; Explain and Analyze draw the plan. Backup and restore use the database's own tools.

## More

Server activity (sessions, cancel, terminate), and for Redis: delete by pattern, the biggest keys, Pub/Sub and Monitor.
