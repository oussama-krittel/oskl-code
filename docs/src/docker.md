title: Docker
order: 11.7
summary: Your containers beside your code: logs as they're written, start, stop, a terminal inside, whole Compose projects.

# Docker

⌥⌘7, or the ship in the icon bar. Every container, running or not, under its Compose project. It works with whatever your `docker` command talks to: Docker Desktop, Colima, OrbStack, Rancher Desktop or Docker Engine. Only the `docker` command is needed.

## The list

The dot says how a container is: green runs, grey is stopped, orange is paused or being changed, red has a problem (a failing health check, or it ended with an error). Under its name are its ports and its image.

- **Point at a container** for a terminal in it, restart, stop or start. **Right-click** for more: open its port in the browser, pause, copy its name, delete.
- **Point at a project** to start, restart or stop all of it.
- **Filter** finds by name, project, image or port.
- With the keyboard: ↑ and ↓, Enter opens, ⌘⌫ deletes, R refreshes.

Deleting asks first. Volumes and images stay.

## A container

Click one to open it in a tab.

- **Logs:** the last 2,000 lines, then each new one as it's written, in colour. ⌘F searches them, ⌘C copies what's selected. When the container is started again, or made again by Compose, its log goes on in the same tab.
- **Details:** its command, ports, volumes, networks and variables. Values that look like passwords are hidden until you click them.
- At the top: its state, links to its ports, and the CPU and memory it's using.

The terminal button opens a shell in the container (`bash`, or `sh` when it has no bash).

## Which Docker

When the `docker` command knows several (contexts), the name at the top of the list chooses one. If the usual one isn't running and another is, that one is used.

When Docker isn't running, the list offers to start what is installed: Colima, Docker Desktop, OrbStack or Rancher Desktop. It never starts one by itself.

Docker is asked only while the list or a container's tab is on screen; otherwise nothing runs.
