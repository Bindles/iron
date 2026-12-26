# iron-framework

The Iron web framework for Rust. The package is `iron-framework`; the library
name is `iron`, so code keeps `use iron::...` and `#[iron::controller]`.

**Website:** <https://iron-docs-hom6sa.freebuff.site> · **Manual:** <https://iron-docs-hom6sa.freebuff.site/docs/readme>

This project is independent of the original Iron framework (2014-2019). The
`iron` name on crates.io belongs to that project. See the
[project README](https://github.com/Bindles/iron/blob/main/README.md) for the manual, the package note and the
examples.

For a built router, `Application::swap_route_table` replaces the live route
table without rebuilding axum; the old table drops when its last request ends.


The batteries rule and the current map are in
[`BATTERIES.md`](https://github.com/Bindles/iron/blob/main/BATTERIES.md). The
CLI generates a model, scaffold or admin, and `iron destroy ...` removes the
files it wrote; the
[manual](https://iron-docs-hom6sa.freebuff.site/docs/readme#the-cli)
lists both commands.
