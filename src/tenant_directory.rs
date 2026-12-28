//! Tenant directory and entity management (ported from Remembra
//! tenant-directory.ts / tenant-entities.ts).
//!
//! A host-side membership authority: organizations carry a membership version
//! that re-authorizes tenant contexts; users, projects, and agents exist inside
//! an organization; project members hold a role (member/manager/admin).

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};
use crate::tenant::{TenantCapability, TenantPrincipal, valid_identifier};

/// Role within a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TenantMembershipRole {
    #[default]
    Member,
    Manager,
    Admin,
}

impl TenantMembershipRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Manager => "manager",
            Self::Admin => "admin",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "member" => Self::Member,
            "manager" => Self::Manager,
            "admin" => Self::Admin,
            _ => return None,
        })
    }
}

/// A user entity inside an organization.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantDirectoryUser {
    pub organization_id: String,
    pub user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// A project entity inside an organization.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantDirectoryProject {
    pub organization_id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// An agent entity inside an organization.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantDirectoryAgent {
    pub organization_id: String,
    pub agent_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// A project membership binding a user id to a role.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantMembership {
    pub organization_id: String,
    pub project_id: String,
    pub user_id: String,
    pub role: TenantMembershipRole,
}

/// A project→agent binding.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantProjectAgent {
    pub organization_id: String,
    pub project_id: String,
    pub agent_id: String,
}

/// One organization record with its membership version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantOrganization {
    pub organization_id: String,
    pub membership_version: u64,
}

/// Full directory snapshot.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TenantDirectorySnapshot {
    pub organizations: Vec<TenantOrganization>,
    pub users: Vec<TenantDirectoryUser>,
    pub projects: Vec<TenantDirectoryProject>,
    pub agents: Vec<TenantDirectoryAgent>,
    pub project_members: Vec<TenantMembership>,
    pub project_agents: Vec<TenantProjectAgent>,
}

/// One audit event emitted by the entity service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantEntityAuditEvent {
    pub action: String,
    pub kind: String,
    pub organization_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    pub outcome: String,
    pub membership_version: String,
}

/// Audit sink for tenant entity changes.
pub type TenantAuditSink = std::sync::Arc<dyn Fn(TenantEntityAuditEvent) + Send + Sync>;

/// In-memory host-side tenant directory.
pub struct TenantDirectory {
    inner: Mutex<DirectoryState>,
    audit: Option<TenantAuditSink>,
}

#[derive(Default)]
struct DirectoryState {
    organizations: HashMap<String, u64>,
    users: HashMap<(String, String), Option<String>>,
    projects: HashMap<(String, String), Option<String>>,
    agents: HashMap<(String, String), TenantDirectoryAgent>,
    project_members: HashMap<(String, String, String), TenantMembershipRole>,
    project_agents: HashMap<(String, String, String), ()>,
}

fn entity_id(value: &str, label: &str) -> Result<String> {
    if !valid_identifier(value) {
        return Err(RememberaError::InvalidInput(format!(
            "invalid {label}: must match [A-Za-z0-9._:-]{{1,128}}"
        )));
    }
    Ok(value.to_string())
}

fn assert_display_name(value: Option<&str>) -> Result<()> {
    if let Some(name) = value
        && (name.is_empty() || name.chars().count() > 256)
    {
        return Err(RememberaError::InvalidInput(
            "displayName must be 1..=256 characters".to_string(),
        ));
    }
    Ok(())
}

impl TenantDirectory {
    /// Create an empty directory.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(DirectoryState::default()),
            audit: None,
        }
    }

    /// Attach an audit sink (builder style).
    #[must_use]
    pub fn with_audit(mut self, audit: TenantAuditSink) -> Self {
        self.audit = Some(audit);
        self
    }

    fn emit(&self, action: &str, kind: &str, org: &str, entity: Option<&str>, version: u64) {
        if let Some(audit) = &self.audit {
            audit(TenantEntityAuditEvent {
                action: action.to_string(),
                kind: kind.to_string(),
                organization_id: org.to_string(),
                entity_id: entity.map(str::to_string),
                outcome: "success".to_string(),
                membership_version: version.to_string(),
            });
        }
    }

    /// Create (or ensure) an organization; returns its membership version.
    pub fn create_organization(&self, organization_id: &str) -> Result<u64> {
        let org = entity_id(organization_id, "organization id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let version = state.organizations.entry(org.clone()).or_insert(1);
        let version = *version;
        drop(state);
        self.emit("create_organization", "organization", &org, None, version);
        Ok(version)
    }

    /// The membership version for an organization, if present.
    #[must_use]
    pub fn get_membership_version(&self, organization_id: &str) -> Option<String> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .organizations
            .get(organization_id)
            .map(|version| version.to_string())
    }

    /// Bump an organization's membership version (invalidates held contexts).
    pub fn bump_membership_version(&self, organization_id: &str) -> Result<u64> {
        let org = entity_id(organization_id, "organization id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let entry = state.organizations.entry(org.clone()).or_insert(1);
        *entry += 1;
        let version = *entry;
        drop(state);
        self.emit(
            "bump_membership_version",
            "organization",
            &org,
            None,
            version,
        );
        Ok(version)
    }

    /// Whether a tenant context is still valid for its membership version.
    #[must_use]
    pub fn verify_context(&self, principal: &TenantPrincipal) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match state.organizations.get(&principal.organization_id) {
            Some(version) => version.to_string() == principal.membership_version,
            None => false,
        }
    }

    /// Insert or update a user.
    pub fn upsert_user(&self, user: TenantDirectoryUser) -> Result<()> {
        entity_id(&user.organization_id, "organization id")?;
        entity_id(&user.user_id, "user id")?;
        assert_display_name(user.display_name.as_deref())?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.users.insert(
            (user.organization_id.clone(), user.user_id.clone()),
            user.display_name,
        );
        let version = state
            .organizations
            .get(&user.organization_id)
            .copied()
            .unwrap_or(0);
        drop(state);
        self.emit(
            "upsert_user",
            "user",
            &user.organization_id,
            Some(&user.user_id),
            version,
        );
        Ok(())
    }

    /// Remove a user and any memberships they hold.
    pub fn remove_user(&self, organization_id: &str, user_id: &str) -> Result<()> {
        entity_id(organization_id, "organization id")?;
        entity_id(user_id, "user id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .users
            .remove(&(organization_id.to_string(), user_id.to_string()));
        state
            .project_members
            .retain(|(org, _, uid), _| !(org == organization_id && uid == user_id));
        let version = state
            .organizations
            .get(organization_id)
            .copied()
            .unwrap_or(0);
        drop(state);
        self.emit(
            "remove_user",
            "user",
            organization_id,
            Some(user_id),
            version,
        );
        Ok(())
    }

    /// Insert or update a project.
    pub fn upsert_project(&self, project: TenantDirectoryProject) -> Result<()> {
        entity_id(&project.organization_id, "organization id")?;
        entity_id(&project.project_id, "project id")?;
        assert_display_name(project.display_name.as_deref())?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.projects.insert(
            (project.organization_id.clone(), project.project_id.clone()),
            project.display_name,
        );
        let version = state
            .organizations
            .get(&project.organization_id)
            .copied()
            .unwrap_or(0);
        drop(state);
        self.emit(
            "upsert_project",
            "project",
            &project.organization_id,
            Some(&project.project_id),
            version,
        );
        Ok(())
    }

    /// Remove a project and its memberships.
    pub fn remove_project(&self, organization_id: &str, project_id: &str) -> Result<()> {
        entity_id(organization_id, "organization id")?;
        entity_id(project_id, "project id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .projects
            .remove(&(organization_id.to_string(), project_id.to_string()));
        state
            .project_members
            .retain(|(org, pid, _), _| !(org == organization_id && pid == project_id));
        state
            .project_agents
            .retain(|(org, pid, _), _| !(org == organization_id && pid == project_id));
        let version = state
            .organizations
            .get(organization_id)
            .copied()
            .unwrap_or(0);
        drop(state);
        self.emit(
            "remove_project",
            "project",
            organization_id,
            Some(project_id),
            version,
        );
        Ok(())
    }

    /// Insert or update an agent.
    pub fn upsert_agent(&self, agent: TenantDirectoryAgent) -> Result<()> {
        entity_id(&agent.organization_id, "organization id")?;
        entity_id(&agent.agent_id, "agent id")?;
        if let Some(user) = &agent.user_id {
            entity_id(user, "user id")?;
        }
        if let Some(project) = &agent.project_id {
            entity_id(project, "project id")?;
        }
        assert_display_name(agent.display_name.as_deref())?;
        let key = (agent.organization_id.clone(), agent.agent_id.clone());
        let org = agent.organization_id.clone();
        let agent_id = agent.agent_id.clone();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.agents.insert(key, agent);
        let version = state.organizations.get(&org).copied().unwrap_or(0);
        drop(state);
        self.emit("upsert_agent", "agent", &org, Some(&agent_id), version);
        Ok(())
    }

    /// Remove an agent.
    pub fn remove_agent(&self, organization_id: &str, agent_id: &str) -> Result<()> {
        entity_id(organization_id, "organization id")?;
        entity_id(agent_id, "agent id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .agents
            .remove(&(organization_id.to_string(), agent_id.to_string()));
        state
            .project_agents
            .retain(|(org, _, aid), _| !(org == organization_id && aid == agent_id));
        let version = state
            .organizations
            .get(organization_id)
            .copied()
            .unwrap_or(0);
        drop(state);
        self.emit(
            "remove_agent",
            "agent",
            organization_id,
            Some(agent_id),
            version,
        );
        Ok(())
    }

    /// Grant a user membership (role) in a project.
    pub fn grant_project_membership(
        &self,
        organization_id: &str,
        project_id: &str,
        user_id: &str,
        role: TenantMembershipRole,
    ) -> Result<()> {
        entity_id(organization_id, "organization id")?;
        entity_id(project_id, "project id")?;
        entity_id(user_id, "user id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.project_members.insert(
            (
                organization_id.to_string(),
                project_id.to_string(),
                user_id.to_string(),
            ),
            role,
        );
        let version = state
            .organizations
            .get(organization_id)
            .copied()
            .unwrap_or(0);
        drop(state);
        self.emit(
            "grant_project_membership",
            "membership",
            organization_id,
            Some(user_id),
            version,
        );
        Ok(())
    }

    /// Revoke a user's membership in a project.
    pub fn revoke_project_membership(
        &self,
        organization_id: &str,
        project_id: &str,
        user_id: &str,
    ) -> Result<()> {
        entity_id(organization_id, "organization id")?;
        entity_id(project_id, "project id")?;
        entity_id(user_id, "user id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.project_members.remove(&(
            organization_id.to_string(),
            project_id.to_string(),
            user_id.to_string(),
        ));
        let version = state
            .organizations
            .get(organization_id)
            .copied()
            .unwrap_or(0);
        drop(state);
        self.emit(
            "revoke_project_membership",
            "membership",
            organization_id,
            Some(user_id),
            version,
        );
        Ok(())
    }

    /// Bind an agent to a project.
    pub fn bind_project_agent(
        &self,
        organization_id: &str,
        project_id: &str,
        agent_id: &str,
    ) -> Result<()> {
        entity_id(organization_id, "organization id")?;
        entity_id(project_id, "project id")?;
        entity_id(agent_id, "agent id")?;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.project_agents.insert(
            (
                organization_id.to_string(),
                project_id.to_string(),
                agent_id.to_string(),
            ),
            (),
        );
        Ok(())
    }

    /// A user's role in a project, if any.
    #[must_use]
    pub fn project_role(
        &self,
        organization_id: &str,
        project_id: &str,
        user_id: &str,
    ) -> Option<TenantMembershipRole> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .project_members
            .get(&(
                organization_id.to_string(),
                project_id.to_string(),
                user_id.to_string(),
            ))
            .copied()
    }

    /// The full directory snapshot (sorted for determinism).
    #[must_use]
    pub fn snapshot(&self) -> TenantDirectorySnapshot {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut organizations: Vec<TenantOrganization> = state
            .organizations
            .iter()
            .map(|(organization_id, membership_version)| TenantOrganization {
                organization_id: organization_id.clone(),
                membership_version: *membership_version,
            })
            .collect();
        organizations.sort_by(|a, b| a.organization_id.cmp(&b.organization_id));

        let mut users: Vec<TenantDirectoryUser> = state
            .users
            .iter()
            .map(
                |((organization_id, user_id), display_name)| TenantDirectoryUser {
                    organization_id: organization_id.clone(),
                    user_id: user_id.clone(),
                    display_name: display_name.clone(),
                },
            )
            .collect();
        users.sort_by(|a, b| {
            a.organization_id
                .cmp(&b.organization_id)
                .then_with(|| a.user_id.cmp(&b.user_id))
        });

        let mut projects: Vec<TenantDirectoryProject> = state
            .projects
            .iter()
            .map(
                |((organization_id, project_id), display_name)| TenantDirectoryProject {
                    organization_id: organization_id.clone(),
                    project_id: project_id.clone(),
                    display_name: display_name.clone(),
                },
            )
            .collect();
        projects.sort_by(|a, b| {
            a.organization_id
                .cmp(&b.organization_id)
                .then_with(|| a.project_id.cmp(&b.project_id))
        });

        let mut agents: Vec<TenantDirectoryAgent> = state.agents.values().cloned().collect();
        agents.sort_by(|a, b| {
            a.organization_id
                .cmp(&b.organization_id)
                .then_with(|| a.agent_id.cmp(&b.agent_id))
        });

        let mut project_members: Vec<TenantMembership> = state
            .project_members
            .iter()
            .map(
                |((organization_id, project_id, user_id), role)| TenantMembership {
                    organization_id: organization_id.clone(),
                    project_id: project_id.clone(),
                    user_id: user_id.clone(),
                    role: *role,
                },
            )
            .collect();
        project_members.sort_by(|a, b| {
            a.organization_id
                .cmp(&b.organization_id)
                .then_with(|| a.project_id.cmp(&b.project_id))
                .then_with(|| a.user_id.cmp(&b.user_id))
        });

        let mut project_agents: Vec<TenantProjectAgent> = state
            .project_agents
            .keys()
            .map(
                |(organization_id, project_id, agent_id)| TenantProjectAgent {
                    organization_id: organization_id.clone(),
                    project_id: project_id.clone(),
                    agent_id: agent_id.clone(),
                },
            )
            .collect();
        project_agents.sort_by(|a, b| {
            a.organization_id
                .cmp(&b.organization_id)
                .then_with(|| a.project_id.cmp(&b.project_id))
                .then_with(|| a.agent_id.cmp(&b.agent_id))
        });

        TenantDirectorySnapshot {
            organizations,
            users,
            projects,
            agents,
            project_members,
            project_agents,
        }
    }

    /// Verify and refresh a principal against the directory.
    ///
    /// Returns the principal with capabilities reduced to what its membership
    /// grants: admins get write/admin, managers write, members read.
    pub fn authorize(&self, principal: &TenantPrincipal) -> Option<TenantPrincipal> {
        if !self.verify_context(principal) {
            return None;
        }
        let mut capabilities = principal.capabilities.clone();
        if let (Some(project), Some(user)) = (&principal.project_id, &principal.user_id) {
            match self.project_role(&principal.organization_id, project, user) {
                Some(TenantMembershipRole::Admin) => {
                    if !capabilities.contains(&TenantCapability::TenantAdmin) {
                        capabilities.push(TenantCapability::TenantAdmin);
                    }
                }
                Some(TenantMembershipRole::Manager)
                    if !capabilities.contains(&TenantCapability::TenantWrite) =>
                {
                    capabilities.push(TenantCapability::TenantWrite);
                }
                _ => {}
            }
        }
        Some(TenantPrincipal {
            capabilities,
            ..principal.clone()
        })
    }
}

impl Default for TenantDirectory {
    fn default() -> Self {
        Self::new()
    }
}
