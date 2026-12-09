//! Rust API for AWS IAM Identity Center sessions and credentials.
//!
//! Use [`Workflow`] for operations that coordinate SSO, persistence, and
//! credential tracking. Use the individual modules to manage those operations
//! separately. The caller supplies application and AWS directories.

pub use sesh_core as snapshots;
pub use sesh_credentials as credentials;
pub use sesh_profile_access::ProfileAccess;
pub use sesh_profiles as profiles;
pub use sesh_sso as sso;
pub use sesh_storage as storage;
pub use sesh_workflow as workflow;
pub use sesh_workflow::{SnapshotPaths, Workflow};
