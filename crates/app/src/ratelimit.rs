//! Rate limits on the attempts that guess or flood: sign-ins, sign-ups, mailed links,
//! requests to join, invite lookups, invitations into workspaces, imports and exports of
//! pages, edits of pages' content from the API and MCP, restores of pages' versions,
//! searches, comments, requests to the MCP server, by identity and by person, OAuth clients
//! registering themselves, the exchanges of each OAuth grant, webhooks' test events, the
//! requests incoming webhooks take, uploads of attachments, and admins' test mails.
//!
//! [`RateLimiter`] is the port; [`MemoryLimiter`] keeps the buckets in this process's
//! memory, which suits one server process. Several would need a shared store behind the
//! same port.

mod memory;

use std::time::Duration;

use async_trait::async_trait;

pub use memory::MemoryLimiter;

/// How many attempts a key gets at once, and how often one more comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quota {
    pub burst: u32,
    pub every: Duration,
}

/// Ten attempts, then one every 30 seconds: what one client gets at each guarded door.
pub const STANDARD: Quota = Quota {
    burst: 10,
    every: Duration::from_secs(30),
};

/// Fifty attempts, then one every 6 seconds: sign-ins to one address from every source
/// together. Looser than [`STANDARD`] per source and address, so a stranger cannot lock the
/// owner out from one source, yet guessing from many places at once stays slow.
pub const ACCOUNT: Quota = Quota {
    burst: 50,
    every: Duration::from_secs(6),
};

/// Sixty requests, then one a second: what each incoming webhook takes.
pub const HOOK: Quota = Quota {
    burst: 60,
    every: Duration::from_secs(1),
};

/// A hundred and twenty requests, then two a second: what one client sends to incoming
/// webhooks together, whether their URLs work or not.
pub const HOOK_CLIENT: Quota = Quota {
    burst: 120,
    every: Duration::from_millis(500),
};

/// Two hundred requests, then four a second: one identity's requests to the MCP server,
/// whose agents work in bursts of tool calls.
pub const MCP: Quota = Quota {
    burst: 200,
    every: Duration::from_millis(250),
};

/// Four hundred requests, then ten a second: one person's requests to the MCP server, with
/// their agents' together, so agents of theirs do not multiply their rate.
pub const MCP_PERSON: Quota = Quota {
    burst: 400,
    every: Duration::from_millis(100),
};

/// A hundred edits, then two a second: one user's edits of pages' content through the API
/// and MCP, each of which may go over the whole page.
pub const EDITS: Quota = Quota {
    burst: 100,
    every: Duration::from_millis(500),
};

/// Sixty searches, then two a second: one user's searches, which the quick search sends as
/// typing pauses.
pub const SEARCHES: Quota = Quota {
    burst: 60,
    every: Duration::from_millis(500),
};

/// Thirty comments, then one every 2 seconds: one identity's comments, each of which may
/// tell many inboxes and mailboxes.
pub const COMMENTS: Quota = Quota {
    burst: 30,
    every: Duration::from_secs(2),
};

/// Sixty uploads, then one a second: one user's attachments, as dropping or pasting a folder
/// of images uploads each at once.
pub const UPLOADS: Quota = Quota {
    burst: 60,
    every: Duration::from_secs(1),
};

/// Three test mails, then one every 20 seconds: what one admin sends from the mail
/// settings, each to an address they type, so the test cannot become a way to mail anyone
/// at will.
pub const TEST_MAILS: Quota = Quota {
    burst: 3,
    every: Duration::from_secs(20),
};

/// What is being limited. Each has its own buckets, keyed by a client's source, an address
/// or a user. A source is what [`client_source`](neon_domain::network::client_source) makes
/// of the client's IP: an IPv4 address, or the /64 network of an IPv6 address, which one
/// machine may take any address of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bucket {
    /// Sign-ins from one source, checked first so a client it stops costs nothing more.
    LoginIp,
    /// Sign-ins to one address from one source.
    LoginIpEmail,
    /// Sign-ins to one address from every source together, but those the account holds a
    /// session from.
    LoginEmail,
    Register,
    /// Verifying an address, and asking for the link again.
    Verify,
    /// Asking for a password reset link, and using one.
    Reset,
    /// Asking to join.
    Join,
    /// Confirming a request to join.
    JoinConfirm,
    /// Looking an invite up for the sign-up form.
    InviteLookup,
    /// Changing one's password, by user.
    PasswordChange,
    /// Inviting into a workspace by address, by inviter: each answer says whether the
    /// address has an account, so probing for addresses is slow.
    WorkspaceInvite,
    /// Looking at an invite link, and joining a workspace by one, by user.
    WorkspaceLinkJoin,
    /// Importing pages, by user: each import reads a whole upload.
    PageImport,
    /// Exporting pages, by user: each export reads every page it holds.
    PageExport,
    /// Editing pages' content through their live documents, by user: each edit may go over
    /// the whole page, twice.
    PageEdit,
    /// Restoring versions of pages, by user: each keeps a whole copy of the page as a
    /// version, and may another of the page as it was.
    PageRestore,
    /// Searching a workspace, by user: each search may read many pages' text.
    Search,
    /// Writing comments, by identity: starting threads, replying and changing a comment.
    Comment,
    /// Requests to the MCP server, by identity: a person or an agent.
    Mcp,
    /// Requests to the MCP server, by person: theirs and their agents' together.
    McpPerson,
    /// OAuth clients registering themselves, by source, an IPv4 address or an IPv6 /64:
    /// anyone may, and each is kept a while.
    OAuthRegister,
    /// Exchanging an OAuth code or refresh token, by grant: each exchange keeps the
    /// refresh token it spent until it expires, to catch a second use.
    OAuthToken,
    /// Requests to incoming webhooks from one source, checked before their URL is looked up.
    IncomingClient,
    /// Requests to one incoming webhook, by webhook.
    IncomingHook,
    /// Test events sent to outgoing webhooks, by user: each is a request to a URL.
    WebhookTest,
    /// Uploads of attachments, by user: each writes a file to the blob store.
    FileUpload,
    /// Test mails from the mail settings, by admin: each goes to an address they choose.
    TestMail,
}

impl Bucket {
    pub const ALL: [Self; 27] = [
        Self::LoginIp,
        Self::LoginIpEmail,
        Self::LoginEmail,
        Self::Register,
        Self::Verify,
        Self::Reset,
        Self::Join,
        Self::JoinConfirm,
        Self::InviteLookup,
        Self::PasswordChange,
        Self::WorkspaceInvite,
        Self::WorkspaceLinkJoin,
        Self::PageImport,
        Self::PageExport,
        Self::PageEdit,
        Self::PageRestore,
        Self::Search,
        Self::Comment,
        Self::Mcp,
        Self::McpPerson,
        Self::OAuthRegister,
        Self::OAuthToken,
        Self::IncomingClient,
        Self::IncomingHook,
        Self::WebhookTest,
        Self::FileUpload,
        Self::TestMail,
    ];

    /// Starts the keys of this bucket, so buckets never share one.
    pub fn prefix(self) -> &'static str {
        match self {
            Self::LoginIp => "login:ip:",
            Self::LoginIpEmail => "login:ip-email:",
            Self::LoginEmail => "login:email:",
            Self::Register => "register:ip:",
            Self::Verify => "verify:ip:",
            Self::Reset => "reset:ip:",
            Self::Join => "join:ip:",
            Self::JoinConfirm => "join-confirm:ip:",
            Self::InviteLookup => "invite:ip:",
            Self::PasswordChange => "password:user:",
            Self::WorkspaceInvite => "workspace-invite:user:",
            Self::WorkspaceLinkJoin => "workspace-link:user:",
            Self::PageImport => "page-import:user:",
            Self::PageExport => "page-export:user:",
            Self::PageEdit => "page-edit:user:",
            Self::PageRestore => "page-restore:user:",
            Self::Search => "search:user:",
            Self::Comment => "comment:user:",
            Self::Mcp => "mcp:user:",
            Self::McpPerson => "mcp:person:",
            Self::OAuthRegister => "oauth-register:source:",
            Self::OAuthToken => "oauth-token:grant:",
            Self::IncomingClient => "hook-in:ip:",
            Self::IncomingHook => "hook-in:hook:",
            Self::WebhookTest => "webhook-test:user:",
            Self::FileUpload => "file-upload:user:",
            Self::TestMail => "test-mail:user:",
        }
    }

    pub fn quota(self) -> Quota {
        match self {
            Self::LoginEmail => ACCOUNT,
            Self::PageEdit => EDITS,
            Self::Search => SEARCHES,
            Self::Comment => COMMENTS,
            Self::Mcp => MCP,
            Self::McpPerson => MCP_PERSON,
            Self::IncomingClient => HOOK_CLIENT,
            Self::IncomingHook => HOOK,
            Self::FileUpload => UPLOADS,
            Self::TestMail => TEST_MAILS,
            _ => STANDARD,
        }
    }
}

/// An attempt over the limit, and how long until the next one is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limited {
    pub retry_after: Duration,
}

/// Counts attempts and says when there were too many.
#[async_trait]
pub trait RateLimiter: Send + Sync + 'static {
    /// Takes an attempt for `key` from the bucket, or says when one is next allowed.
    async fn check(&self, bucket: Bucket, key: &str) -> Result<(), Limited>;
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn buckets_have_distinct_prefixes() {
        let prefixes: HashSet<&str> = Bucket::ALL.iter().map(|b| b.prefix()).collect();

        assert_eq!(prefixes.len(), Bucket::ALL.len());
        assert!(prefixes.iter().all(|prefix| prefix.ends_with(':')));
    }

    #[test]
    fn only_the_buckets_named_here_have_quotas_of_their_own() {
        for bucket in Bucket::ALL {
            let want = match bucket {
                Bucket::LoginEmail => ACCOUNT,
                Bucket::PageEdit => EDITS,
                Bucket::Search => SEARCHES,
                Bucket::Comment => COMMENTS,
                Bucket::Mcp => MCP,
                Bucket::McpPerson => MCP_PERSON,
                Bucket::IncomingClient => HOOK_CLIENT,
                Bucket::IncomingHook => HOOK,
                Bucket::FileUpload => UPLOADS,
                Bucket::TestMail => TEST_MAILS,
                _ => STANDARD,
            };
            assert_eq!(bucket.quota(), want, "{bucket:?}");
        }
    }
}
