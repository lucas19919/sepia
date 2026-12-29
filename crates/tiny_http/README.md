# tiny_http, as Sepia uses it

[tiny_http](https://github.com/tiny-http/tiny-http) 0.12.0, under its own licences (MIT or Apache 2.0, beside this file).
Headers and answers (`common.rs`, `response.rs`) are as released, without what Sepia doesn't use. How connections are
taken and requests are read (`lib.rs`, `client.rs`, `request.rs`) is written anew, because the release:

- let one connection wait for another to end, when two came at the same moment
- kept the rest of a request that wasn't read to its end, and took it for the next one
- set aside as much memory as a request said it would send
- had no limit on how long, how large or how many
- stopped taking connections for good after one failure, such as too many open files
