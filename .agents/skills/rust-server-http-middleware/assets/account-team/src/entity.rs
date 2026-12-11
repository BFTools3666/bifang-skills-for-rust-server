//! SeaORM entities for the reference schema in `migrations/`.
//!
//! A host that shares the database can query these tables with the same types.

macro_rules! no_relations {
    () => {
        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    };
}

/// Registered accounts and their credential version.
pub mod accounts {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "accounts")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub username: String,
        pub email: String,
        pub display_name: String,
        pub password_hash: String,
        pub enabled: bool,
        pub token_version: i64,
        pub last_login_at: Option<i64>,
        pub created_at: i64,
        pub updated_at: i64,
    }

    no_relations!();
}

/// Refresh-token sessions, one per signed-in device.
pub mod account_sessions {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "account_sessions")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub account_id: String,
        pub refresh_id: String,
        pub expires_at: i64,
    }

    no_relations!();
}

/// Teams, each owned by one account.
pub mod organizations {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "organizations")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub name: String,
        pub owner_id: String,
    }

    no_relations!();
}

/// Current and former team memberships.
pub mod team_members {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "team_members")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub organization_id: String,
        pub account_id: String,
        pub nickname: String,
        pub active: bool,
        pub version: i64,
    }

    no_relations!();
}

/// Team-scoped roles.
pub mod team_roles {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "team_roles")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub organization_id: String,
        pub code: String,
        pub name: String,
        pub protected: bool,
        pub version: i64,
    }

    no_relations!();
}

/// Permission codes granted by a role.
pub mod team_role_permissions {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "team_role_permissions")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub role_id: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub code: String,
    }

    no_relations!();
}

/// Role bindings for a member within the same team.
pub mod team_member_roles {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "team_member_roles")]
    pub struct Model {
        pub organization_id: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub member_id: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub role_id: String,
    }

    no_relations!();
}

/// The team each account last switched to.
pub mod team_selections {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "team_selections")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub account_id: String,
        pub organization_id: String,
    }

    no_relations!();
}

/// Invitations, one per team and invited account.
pub mod team_invitations {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "team_invitations")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub organization_id: String,
        pub account_id: String,
        pub status: String,
        pub version: i64,
        pub expires_at: i64,
    }

    no_relations!();
}

/// Active members of enabled accounts, read from the `active_team_members` view.
pub mod active_team_members {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "active_team_members")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub account_id: String,
        pub organization_id: String,
        pub display_name: String,
        pub owner: bool,
        pub version: i64,
    }

    no_relations!();
}

/// Email challenge reservations and the active code MAC.
pub mod verification_codes {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "verification_codes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub target: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub purpose: String,
        pub reservation_id: Option<String>,
        pub reserved_at: i64,
        pub reservation_day: i64,
        pub daily_count: i64,
        pub active_id: Option<String>,
        pub active_mac: Option<Vec<u8>>,
        pub active_expires_at: Option<i64>,
        pub attempts: i64,
    }

    no_relations!();
}
