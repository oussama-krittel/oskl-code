title: Docker
order: 11.7
summary: Containers, Compose projects, images, volumes and networks beside your code, with a live dashboard, logs, files and a clean-up.

# Docker

⌥⌘7, or the ship in the icon bar. It works with Docker Desktop, Colima, OrbStack, Rancher Desktop, Docker Engine or any other engine your `docker` command knows.

## The list

Four groups, each folded or open: **Containers** (under their Compose projects), **Images**, **Volumes** and **Networks**.

The dot says how a container is: green runs, grey is stopped, orange is paused or being changed, red has a problem (a failing health check, or it ended with an error).

- **Point at a row** for what's done often: a terminal in it, restart, stop, start.
- **Right-click** for the rest: open its port in the browser, pause, copy its name, delete.
- **Click** opens it in a tab: a container, a project, or a volume's files.
- **Filter** looks through all four groups: a name, a project, an image, a port.
- With the keyboard: ↑ and ↓, ← and → fold and open, Enter opens, ⌘⌫ deletes, R refreshes.

Deleting always asks first.

## The dashboard

The squares at the top of the list, or ⌥⌘7 when no Docker tab is open. Everything in one tab:

- **Containers:** each with its CPU and memory, live, and what all of them use together over the last five minutes. *Only running* hides the rest.
- **Images:** their size, and the containers made from them. ▶ runs one: a name, ports, variables and volumes, if you need them.
- **Volumes:** who uses each. *Measure* says how much they take.
- **Networks:** who is on each, and at which address.
- **Clean Up:** what nothing uses, and the space it takes: stopped containers, images, the build cache, networks. You choose, and see what goes before it does. Volumes are never chosen for you: their data can't be brought back.

## Compose projects

Click a project in the list, or the ship above an open Compose file. Projects in your folder that were never started are in the list too, as *Not started*.

- On the left, its services. On the right, everything they write, together, as it's written.
- **Start**, **Stop**, **Restart** act on all of it.
- **Apply Changes** makes what you changed in the file (`compose up`), **Rebuild** builds its images again first, and the arrow gets newer images.
- The bin takes it down (`compose down`): its containers and networks go, its volumes stay.

What Compose says shows while it works. If it fails, its words stay there for you to read.

This needs Compose (`docker compose`, or `docker-compose`). When it's missing, the tab says how to install it.

## A container

- **Logs:** the last 2,000 lines, then each new one as it's written, in colour. ⌘F searches them, ⌘C copies what's selected. When the container is started again, or made again by Compose, its log goes on in the same tab.
- **Stats:** CPU, memory, network and disk over the last five minutes.
- **Files:** its folders. Click a file to read it, right-click to save it on your computer, and *Copy In…* puts files of yours into the folder. It works for a stopped container too.
- **Details:** its command, ports, volumes, networks and variables. Values that look like passwords are hidden until you click them.

The terminal button opens a shell in the container (`bash`, or `sh` when it has no bash).

## A volume's files

Click a volume. Its files are read through a small container of the app's own that can only look, never write, and that goes away when you close the tab. It needs an image of about 4 MB (`busybox`). When you have none like it, the tab asks before downloading it.

## Dockerfiles and Compose files

Both are coloured, and checked as you type: an instruction that doesn't exist, a stage or a service that isn't there, a port or an indentation that can't be right. Suggestions know the instructions, your stages, your services and your files.

Above a Dockerfile, the ship builds its image in a terminal.

## Which Docker

When there are several, the name at the top of the list chooses one. If the usual one isn't running and another is, that one is used.

When Docker isn't running, the list offers to start what is installed: Colima, Docker Desktop, OrbStack or Rancher Desktop. It never starts one by itself.

The power button at the top of the list stops it. If containers are running, it says which ones first. A Docker that belongs to the system (Docker Engine on Linux) or to another computer isn't stopped from here.

Docker is asked only while something of it is on screen. Otherwise nothing runs.
