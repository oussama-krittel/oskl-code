title: API client
order: 11
summary: HTTP, WebSocket and gRPC requests, with collections kept in Git.

# API client

The API view (⌥⌘5): send requests and keep them in collections, next to your code.

![The API client with a GET request and its answer](img/api.png)

## Collections

Collections are [Bruno](https://www.usebruno.com) folders: `.bru` files in `bruno/` in your project. They're plain text you diff and keep in Git, and Bruno opens them too.

A collection can also come from a URL (an OpenAPI or Postman file): refreshing it updates what came from the URL and keeps what you added.

## Requests

- HTTP, WebSocket and gRPC.
- Environments and variables. A request inherits auth, headers and variables from its folder and collection, and can have variables of its own.
- Scripts before and after a request, tests on the answer.
- A mock server, and docs exported to Markdown or HTML.
