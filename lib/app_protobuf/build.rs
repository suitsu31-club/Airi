//! Compiles the workspace `proto/` tree into Rust with `tonic-prost-build`.
//! Every `.proto` file is listed here; `src/lib.rs` re-exports each package.

const PROTOS: &[&str] = &[
    "../../proto/base/edge/site.proto",
    "../../proto/auth/api/session.proto",
    "../../proto/auth/api/service_account_secret.proto",
    "../../proto/auth/api/passkey.proto",
    "../../proto/auth/api/password.proto",
    "../../proto/auth/api/totp.proto",
    "../../proto/auth/api/contact_verification.proto",
    "../../proto/auth/api/upstream_provider.proto",
    "../../proto/auth/api/upstream_identity.proto",
    "../../proto/auth/api/audit.proto",
    "../../proto/auth/api/enrolment_link.proto",
    "../../proto/auth/api/sign_in_settings.proto",
    "../../proto/auth/edge/sign_in.proto",
    "../../proto/auth/edge/passkey.proto",
    "../../proto/auth/edge/password.proto",
    "../../proto/auth/edge/totp.proto",
    "../../proto/auth/edge/email_code.proto",
    "../../proto/auth/edge/upstream.proto",
    "../../proto/connection/api/application.proto",
    "../../proto/connection/api/signing_key.proto",
    "../../proto/connection/api/saml_certificate.proto",
    "../../proto/connection/api/portal.proto",
    "../../proto/connection/api/webhook.proto",
    "../../proto/connection/edge/authorization.proto",
    "../../proto/connection/edge/forward_auth.proto",
    "../../proto/connection/edge/logout.proto",
    "../../proto/membership/api/common.proto",
    "../../proto/membership/api/member.proto",
    "../../proto/membership/api/service_account.proto",
    "../../proto/membership/api/group.proto",
    "../../proto/membership/api/role.proto",
    "../../proto/membership/api/invitation.proto",
    "../../proto/membership/api/access_rule.proto",
    "../../proto/membership/api/join_request.proto",
    "../../proto/membership/api/site.proto",
    "../../proto/membership/edge/invitation.proto",
    "../../proto/notification/api/inbox.proto",
    "../../proto/notification/api/preference.proto",
    "../../proto/notification/api/mail.proto",
    "../../proto/example/api/member_number.proto",
];

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../../proto");
    tonic_prost_build::configure()
        .build_server(true)
        .build_client(true)
        // A wire type, built once per message: its OIDC variant's size
        // costs nothing worth a box.
        .enum_attribute(
            ".app.connection.api.Application.protocol",
            "#[allow(clippy::large_enum_variant)]",
        )
        .compile_protos(PROTOS, &["../../proto"])
}
