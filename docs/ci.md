# Continuous integration

CI runs only after a merge to `main` and on tags; pull requests run nothing,
so run the [checks](build-and-test.md#checks) your change touches before
pushing. Two workflows each check one half of the repository and push its
[container image](deployment.md#container-images):

| Workflow | Runs after a merge to `main` that changes | Checks | Pushes |
|---|---|---|---|
| `backend.yml` | the Rust workspace or what it is built from: protobuf definitions, migrations, offline query data | format, clippy, the migrations, the offline query data, the Rust tests | the `app-server` image |
| `frontend.yml` | the Bun workspace or the protobuf definitions | the generated protobuf code is current, `bun run check` in every package | the `dashboard` image |

A tag runs both, whatever it changed, and fails unless it points at a commit
on `main`.

Started by hand only:

- the `Conformance` workflow, the
  [OpenID conformance](build-and-test.md#openid-conformance) run;
- the [browser test](build-and-test.md#browser-test) has no workflow: run it
  locally.
