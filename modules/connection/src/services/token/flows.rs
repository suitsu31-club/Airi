//! The transactions of the token endpoint: issuing a grant's first tokens,
//! and rotating a refresh token.

use crate::entities::db::session_application::{
    InsertSessionApplication, SessionApplicationEntity,
};
use crate::entities::db::token::{
    AccessTokenEntity, DeleteTokenGrant, ExtendTokenGrant, InsertAccessToken, InsertRefreshToken,
    InsertTokenGrant, LockRefreshToken, MarkRefreshTokenUsed, RefreshTokenEntity, TokenGrantEntity,
};
use crate::services::try_run;
use crate::utils::token::TokenHash;
use base::Error;
use kanau::processor::Processor;
use membership::services::authz_cache::committed;
use sqlx::Postgres;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};

tx_effect! {
    enum TokenEffect {
        write TokenGrantEntity,
        write AccessTokenEntity,
        write RefreshTokenEntity,
        write SessionApplicationEntity,
    }
}

/// A new grant and its first tokens.
pub(super) struct Issue {
    pub grant: TokenGrantEntity,
    pub access: AccessTokenEntity,
    pub refresh: Option<RefreshTokenEntity>,
}

/// Store `issue` in one transaction, recording that the grant's application
/// signed in through its session. A session that ended meanwhile fails with
/// the `token_grant_session` foreign key violation.
pub(super) async fn issue(db: &Db<PgSource, ReadWrite>, issue: Issue) -> Result<(), Error> {
    committed(
        db.process(Transaction(IssueTokensFlow::Start(Box::new(issue))))
            .await,
    )
}

enum IssueTokensFlow {
    Start(Box<Issue>),
    End(TxEnd<IssueTokensFlow>),
}

impl From<TxEnd<IssueTokensFlow>> for IssueTokensFlow {
    fn from(end: TxEnd<IssueTokensFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for IssueTokensFlow {
    type Capability = TokenEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let Issue {
            grant,
            access,
            refresh,
        } = match state {
            Self::Start(issue) => *issue,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let session = grant.session_id;
        let application_id = grant.application_id;
        let now = grant.created_at;
        try_run!(tx, InsertTokenGrant { grant });
        if let Some(session_id) = session {
            try_run!(
                tx,
                InsertSessionApplication {
                    session_id,
                    application_id,
                    now,
                }
            );
        }
        try_run!(tx, InsertAccessToken { token: access });
        if let Some(token) = refresh {
            try_run!(tx, InsertRefreshToken { token });
        }
        tx.end(Self::End(TxEnd::Commit {
            output: (),
            report: (),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

/// Exchanging refresh token `old_hash` at `now` for `refresh` and `access`;
/// the grant then lasts until `grant_expires_at` at least.
pub(super) struct Rotation {
    pub old_hash: TokenHash,
    pub now: PrimitiveDateTime,
    pub access: AccessTokenEntity,
    pub refresh: RefreshTokenEntity,
    pub grant_expires_at: PrimitiveDateTime,
}

/// How a rotation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RotationOutcome {
    /// The new tokens replace the old refresh token.
    Rotated,
    /// The old token was used meanwhile: its grant is deleted.
    Reused,
    /// The old token is gone with its grant.
    Gone,
}

/// Run `rotation` in one transaction, holding the old token's row lock, so
/// of two concurrent uses one rotates and the other revokes the grant.
pub(super) async fn rotate(
    db: &Db<PgSource, ReadWrite>,
    rotation: Rotation,
) -> Result<RotationOutcome, Error> {
    committed(
        db.process(Transaction(RotateRefreshTokenFlow::Start(rotation)))
            .await,
    )
}

enum RotateRefreshTokenFlow {
    Start(Rotation),
    End(TxEnd<RotateRefreshTokenFlow>),
}

impl From<TxEnd<RotateRefreshTokenFlow>> for RotateRefreshTokenFlow {
    fn from(end: TxEnd<RotateRefreshTokenFlow>) -> Self {
        Self::End(end)
    }
}

impl RotateRefreshTokenFlow {
    fn commit(outcome: RotationOutcome) -> Self {
        Self::End(TxEnd::Commit {
            output: outcome,
            report: (),
        })
    }
}

impl TxFlow for RotateRefreshTokenFlow {
    type Capability = TokenEffect;
    type Database = Postgres;
    type Commit = RotationOutcome;
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let rotation = match state {
            Self::Start(rotation) => rotation,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let Some(old) = try_run!(
            tx,
            LockRefreshToken {
                token_hash: rotation.old_hash
            }
        ) else {
            return tx.end(Self::commit(RotationOutcome::Gone)).await;
        };
        if old.used_at.is_some() {
            try_run!(tx, DeleteTokenGrant { id: old.grant_id });
            return tx.end(Self::commit(RotationOutcome::Reused)).await;
        }
        try_run!(
            tx,
            MarkRefreshTokenUsed {
                token_hash: rotation.old_hash,
                at: rotation.now,
            }
        );
        try_run!(
            tx,
            InsertRefreshToken {
                token: rotation.refresh
            }
        );
        try_run!(
            tx,
            InsertAccessToken {
                token: rotation.access
            }
        );
        try_run!(
            tx,
            ExtendTokenGrant {
                id: old.grant_id,
                expires_at: rotation.grant_expires_at,
            }
        );
        tx.end(Self::commit(RotationOutcome::Rotated)).await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}
