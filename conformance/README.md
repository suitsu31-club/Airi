# OpenID conformance

Runs the [OpenID Foundation conformance suite](https://gitlab.com/openid/conformance-suite)
against Airi's OpenID provider: the **Config OP** plan
(`oidcc-config-certification-test-plan`) and the **Basic OP** plan
(`oidcc-basic-certification-test-plan`, with discovery and static clients).

It is started by hand, not on every pull request: a run builds both
container images and takes the suite's scripted browser through every
module. Run it before a release and after a change to
`modules/connection`'s OIDC endpoints, locally or with the `Conformance`
workflow (`gh workflow run conformance.yml`). The browser test in
[`typescript/e2e`](../typescript/e2e/README.md) runs on every pull request.

## Running it

```sh
conformance/run.sh
```

Needs Docker with Compose, Bun, `curl`, `openssl`, a Chromium for Playwright
(`cd typescript/e2e && bunx playwright install chromium`, or `E2E_CHROMIUM`
naming a system one), and the ports 8443, 9443 and 18089 free on loopback.

The script:

1. builds `app-server` and the dashboard from this checkout
   ([`docker/`](../docker)) and starts them in one Compose project with
   PostgreSQL, Redis, Iggy, and Caddy in front as `https://airi.test:9443`,
   the one origin a deployment has;
2. migrates and seeds, sets the web origin and the issuer to that origin,
   and turns off sign-in lockouts (`@auth/fail_to_ban`), because the suite
   signs one user in dozens of times from one address;
3. creates the administrator `conformance`, and through the admin console
   (Playwright, `typescript/e2e/conformance/seed.spec.ts`) gives it a
   password and registers the suite's three clients, written to
   `config.json` from `config.template.json`;
4. starts the suite and runs both plans with its `run-test-plan.py`;
5. stops everything, and exits with the runner's status: 0 when every
   module passed, or ended as `expected-skips.json` and
   `expected-failures.json` say.

The clients are confidential and exempt from PKCE (`require_pkce` off): the
Basic OP plan sends none.

## Reading the results

`results/` holds the suite's export of each plan (a `.zip` with every
module's log), and after a failed run `compose.log`. For the suite's own
pages, keep the stack up and open them:

```sh
conformance/run.sh --keep
# https://localhost.emobix.co.uk:8443/  (the name resolves to 127.0.0.1)
docker compose -f conformance/compose.yaml down --volumes   # when done
```

With `--verbose`, the runner prints for each unexpected result the entry
that would make it expected.

## Expected results

Every module must end PASSED or REVIEW (a screenshot a person looks at),
except:

| Module | Ends | Why |
|---|---|---|
| `oidcc-scope-address`, `oidcc-scope-phone`, `oidcc-scope-all` | SKIPPED | Airi has no `address` or `phone` scope; discovery lists neither. |
| `oidcc-unsigned-request-object-supported-correctly-or-rejected-as-unsupported` | SKIPPED | Airi takes no request objects (`request_parameter_supported: false`). |
| `oidcc-scope-profile`, `oidcc-alternate-happy-flow` | WARNING | Of the `profile` claims a member has `name`, `preferred_username` and `updated_at`; a claim without a value is left out. |
| `oidcc-scope-email` (and `oidcc-alternate-happy-flow`) | WARNING | The suite signs in as the bootstrap administrator, which has no email address, so `email` and `email_verified` are left out. |
| `oidcc-ensure-request-with-acr-values-succeeds` | WARNING | Airi issues no `acr` claim; the request still succeeds. |
| `oidcc-claims-essential` | WARNING | Airi ignores the `claims` request parameter. |

Four modules end REVIEW, each with a screenshot of the page the suite's
browser was shown: `oidcc-prompt-login` and `oidcc-max-age-1` (the sign-in
page, asked for again), and `oidcc-ensure-registered-redirect-uri` and
`oidcc-ensure-request-object-with-redirect-uri` (Airi's error page for a
redirect URI that is not registered, instead of a redirect to it).

A FAILURE is never expected: `expected-failures.json` holds warnings only.
A new failure is a defect in `modules/connection` or in the browser tasks of
`config.template.json`, and is fixed there.

## The scripted browser

The suite signs in with its own browser (HtmlUnit), which does not run the
dashboard's JavaScript. The `browser` tasks of `config.template.json` drive
the sign-in, password and consent forms as plain HTML posts; that those
pages work without JavaScript is part of what this run checks.

## Updating the suite

`SUITE_TAG` (default in `run.sh`) names the suite's release, for its images
and for the runner scripts downloaded to `.suite/<tag>/`. To move to a new
release, run with the new tag (`SUITE_TAG=release-vX.Y.Z conformance/run.sh`),
bring `expected-skips.json` and `expected-failures.json` in line with what
`--verbose` prints, then change the default.
