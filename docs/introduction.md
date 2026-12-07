# Introduction

Airi is an identity provider for clubs and small teams, and a template for
building your internal services on top of it. It works two ways:

- **As a service.** An unmodified clone runs as the IdP for one organization:
  a member directory, groups and roles, sign-in, and single sign-on to your
  other applications. [Running Airi](quick-start.md) covers it.
- **As a template.** Write your own modules beside the core ones. They key
  their data by member ID, react to membership events, and check permissions
  with the same proof the core modules use.
  [Building on Airi](template.md) covers it.

## Features

{{#include ../README.md:features}}

## Modules

Airi's behaviour lives in modules, one crate each under `modules/`. A
module's README is its reference: what it owns, its events, permissions and
settings.

| Module | Owns |
|---|---|
| [`base`](https://github.com/suitsu31-club/Airi/blob/main/modules/base/README.md) | Errors, configuration, the caller and permission-proof contract |
| [`mailer`](https://github.com/suitsu31-club/Airi/blob/main/modules/mailer/README.md) | Sending rendered email through a relay |
| [`notification`](https://github.com/suitsu31-club/Airi/blob/main/modules/notification/README.md) | Messages to a person: channels, templates, preferences, inbox |
| [`membership`](https://github.com/suitsu31-club/Airi/blob/main/modules/membership/README.md) | Directory, groups, roles and grants, access rules, invitations |
| [`auth`](https://github.com/suitsu31-club/Airi/blob/main/modules/auth/README.md) | Credentials, sessions, the login flow, upstream login, service accounts |
| [`connection`](https://github.com/suitsu31-club/Airi/blob/main/modules/connection/README.md) | Application registry, OIDC, SAML, forward-auth, webhooks |
| [`example`](https://github.com/suitsu31-club/Airi/blob/main/modules/example/README.md) | A worked example of a module of your own: member numbers |

## Stack

Rust on [wakuwaku](https://www.wakuwaku.rs/en), with PostgreSQL, Redis and
Apache Iggy, and a SvelteKit web front end that calls the backend over gRPC.
Three programs make a deployment ([Deployment](deployment.md)):
`app-server`, which runs the modules, `manage-tool`, which prepares what
`app-server` needs, and the dashboard, the web app members and
administrators use.
