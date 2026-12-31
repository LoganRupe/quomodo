export interface MongoIdObj {
    $oid: string;
}
export type MongoId = MongoIdObj;
/** The levels of permission that a User or UserGroup can have on a resource. */
export declare enum PermissionLevel {
    /** No permissions. */
    None = "None",
    /** Can read resource information and config */
    Read = "Read",
    /** Can execute actions on the resource */
    Execute = "Execute",
    /** Can update the resource configuration */
    Write = "Write"
}
export interface PermissionLevelAndSpecifics {
    level: PermissionLevel;
    specific: Array<SpecificPermission>;
}
export type I64 = number;
export interface Resource<Config, Info> {
    /**
     * The Mongo ID of the resource.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of serialized Resource<T>) }`
     */
    _id?: MongoId;
    /**
     * The resource name.
     * This is guaranteed unique among others of the same resource type.
     */
    name: string;
    /** A description for the resource */
    description?: string;
    /** Mark resource as a template */
    template?: boolean;
    /** Tag Ids */
    tags?: string[];
    /** Resource-specific information (not user configurable). */
    info?: Info;
    /** Resource-specific configuration. */
    config?: Config;
    /**
     * Set a base permission level that all users will have on the
     * resource.
     */
    base_permission?: PermissionLevelAndSpecifics | PermissionLevel;
    /** When description last updated */
    updated_at?: I64;
}
export declare enum ScheduleFormat {
    English = "English",
    Cron = "Cron"
}
export declare enum FileFormat {
    KeyValue = "key_value",
    Toml = "toml",
    Yaml = "yaml",
    Json = "json"
}
export interface ActionConfig {
    /** Whether this action should run at startup. */
    run_at_startup: boolean;
    /** Choose whether to specify schedule as regular CRON, or using the english to CRON parser. */
    schedule_format?: ScheduleFormat;
    /**
     * Optionally provide a schedule for the procedure to run on.
     *
     * There are 2 ways to specify a schedule:
     *
     * 1. Regular CRON expression:
     *
     * (second, minute, hour, day, month, day-of-week)
     * ```text
     * 0 0 0 1,15 * ?
     * ```
     *
     * 2. "English" expression via [english-to-cron](https://crates.io/crates/english-to-cron):
     *
     * ```text
     * at midnight on the 1st and 15th of the month
     * ```
     */
    schedule?: string;
    /**
     * Whether schedule is enabled if one is provided.
     * Can be used to temporarily disable the schedule.
     */
    schedule_enabled: boolean;
    /**
     * Optional. A TZ Identifier. If not provided, will use Core local timezone.
     * https://en.wikipedia.org/wiki/List_of_tz_database_time_zones.
     */
    schedule_timezone?: string;
    /** Whether to send alerts when the schedule was run. */
    schedule_alert: boolean;
    /** Whether to send alerts when this action fails. */
    failure_alert: boolean;
    /** Whether incoming webhooks actually trigger action. */
    webhook_enabled: boolean;
    /**
     * Optionally provide an alternate webhook secret for this procedure.
     * If its an empty string, use the default secret from the config.
     */
    webhook_secret?: string;
    /**
     * Whether deno will be instructed to reload all dependencies,
     * this can usually be kept false outside of development.
     */
    reload_deno_deps?: boolean;
    /**
     * Typescript file contents using pre-initialized `komodo` client.
     * Supports variable / secret interpolation.
     */
    file_contents?: string;
    /**
     * Specify the format in which the arguments are defined.
     * Default: `key_value` (like environment)
     */
    arguments_format?: FileFormat;
    /** Default arguments to give to the Action for use in the script at `ARGS`. */
    arguments?: string;
}
/** Represents an empty json object: `{}` */
export interface NoData {
}
export type Action = Resource<ActionConfig, NoData>;
export interface ResourceListItem<Info> {
    /** The resource id */
    id: string;
    /** The resource type, ie `Server` or `Deployment` */
    type: ResourceTarget["type"];
    /** The resource name */
    name: string;
    /** Whether resource is a template */
    template: boolean;
    /** Tag Ids */
    tags: string[];
    /** Resource specific info */
    info: Info;
}
export declare enum ActionState {
    /** Currently running */
    Running = "Running",
    /** Last clone / pull successful (or never cloned) */
    Ok = "Ok",
    /** Last clone / pull failed */
    Failed = "Failed",
    /** Unknown case */
    Unknown = "Unknown"
}
export interface ActionListItemInfo {
    /** Whether last action run successful */
    state: ActionState;
    /** Action last successful run timestamp in ms. */
    last_run_at?: I64;
    /**
     * If the action has schedule enabled, this is the
     * next scheduled run time in unix ms.
     */
    next_scheduled_run?: I64;
    /**
     * If there is an error parsing schedule expression,
     * it will be given here.
     */
    schedule_error?: string;
}
export type ActionListItem = ResourceListItem<ActionListItemInfo>;
export declare enum TagQueryBehavior {
    /** Returns resources which have strictly all the tags */
    All = "All",
    /** Returns resources which have one or more of the tags */
    Any = "Any"
}
export declare enum TemplatesQueryBehavior {
    /** Include templates in results. Default. */
    Include = "Include",
    /** Exclude templates from results. */
    Exclude = "Exclude",
    /** Results *only* includes templates. */
    Only = "Only"
}
/** Passing empty Vec is the same as not filtering by that field */
export interface ResourceQuery<T> {
    /**
     * List of search terms. Names must contain
     * all terms to match.
     */
    terms?: string[];
    /** List of exact names to return */
    names?: string[];
    /** Pass Vec of tag ids or tag names */
    tags?: string[];
    /** 'All' or 'Any' */
    tag_behavior?: TagQueryBehavior;
    templates?: TemplatesQueryBehavior;
    specific?: T;
}
export interface ActionQuerySpecifics {
    /**
     * Query only for Actions matching these states.
     * If empty, does not filter by state.
     */
    states?: ActionState[];
    /**
     * Query only for Actions with (or without)
     * a schedule configured.
     */
    scheduled?: boolean;
}
export type ActionQuery = ResourceQuery<ActionQuerySpecifics>;
export type AlerterEndpoint = 
/** Send alert serialized to JSON to an http endpoint. */
{
    type: "Custom";
    params: CustomAlerterEndpoint;
}
/** Send alert to a Slack app */
 | {
    type: "Slack";
    params: SlackAlerterEndpoint;
}
/** Send alert to a Discord app */
 | {
    type: "Discord";
    params: DiscordAlerterEndpoint;
}
/** Send alert to Ntfy */
 | {
    type: "Ntfy";
    params: NtfyAlerterEndpoint;
}
/** Send alert to Pushover */
 | {
    type: "Pushover";
    params: PushoverAlerterEndpoint;
};
/** Used to reference a specific resource across all resource types */
export type ResourceTarget = {
    type: "System";
    id: string;
} | {
    type: "Server";
    id: string;
} | {
    type: "Stack";
    id: string;
} | {
    type: "Repo";
    id: string;
} | {
    type: "Procedure";
    id: string;
} | {
    type: "Action";
    id: string;
} | {
    type: "Alerter";
    id: string;
} | {
    type: "ResourceSync";
    id: string;
};
/** Types of maintenance schedules */
export declare enum MaintenanceScheduleType {
    /** Daily at the specified time */
    Daily = "Daily",
    /** Weekly on the specified day and time */
    Weekly = "Weekly",
    /** One-time maintenance on a specific date and time */
    OneTime = "OneTime"
}
/** Represents a scheduled maintenance window */
export interface MaintenanceWindow {
    /** Name for the maintenance window (required) */
    name: string;
    /** Description of what maintenance is performed (optional) */
    description?: string;
    /**
     * The type of maintenance schedule:
     * - Daily (default)
     * - Weekly
     * - OneTime
     */
    schedule_type?: MaintenanceScheduleType;
    /** For Weekly schedules: Specify the day of the week (Monday, Tuesday, etc.) */
    day_of_week?: string;
    /** For OneTime window: ISO 8601 date format (YYYY-MM-DD) */
    date?: string;
    /** Start hour in 24-hour format (0-23) (optional, defaults to 0) */
    hour?: number;
    /** Start minute (0-59) (optional, defaults to 0) */
    minute?: number;
    /** Duration of the maintenance window in minutes (required) */
    duration_minutes: number;
    /**
     * Timezone for maintenance window specificiation.
     * If empty, will use Core timezone.
     */
    timezone?: string;
    /** Whether this maintenance window is currently enabled */
    enabled: boolean;
}
export interface AlerterConfig {
    /** Whether the alerter is enabled */
    enabled?: boolean;
    /**
     * Where to route the alert messages.
     *
     * The endpoint url (and the ntfy email) may contain `[[NAME]]`
     * references, resolved from `secrets_collection` when an alert is sent.
     * Webhook urls carry their token, so keep them in the secret store.
     *
     * Default: Custom endpoint `http://localhost:7000`
     */
    endpoint?: AlerterEndpoint;
    /**
     * The secret store collection `[[NAME]]` references in the endpoint
     * resolve from. Required if the endpoint references a secret.
     */
    secrets_collection?: string;
    /**
     * Only send specific alert types.
     * If empty, will send all alert types.
     */
    alert_types?: AlertData["type"][];
    /**
     * Only send alerts on specific resources.
     * If empty, will send alerts for all resources.
     */
    resources?: ResourceTarget[];
    /** DON'T send alerts on these resources. */
    except_resources?: ResourceTarget[];
    /** Scheduled maintenance windows during which alerts will be suppressed. */
    maintenance_windows?: MaintenanceWindow[];
}
export type Alerter = Resource<AlerterConfig, undefined>;
export interface AlerterListItemInfo {
    /** Whether alerter is enabled for sending alerts */
    enabled: boolean;
    /** The type of the alerter, eg. `Slack`, `Custom` */
    endpoint_type: AlerterEndpoint["type"];
}
export type AlerterListItem = ResourceListItem<AlerterListItemInfo>;
export interface AlerterQuerySpecifics {
    /**
     * Filter alerters by enabled.
     * - `None`: Don't filter by enabled
     * - `Some(true)`: Only include alerts with `enabled: true`
     * - `Some(false)`: Only include alerts with `enabled: false`
     */
    enabled?: boolean;
    /**
     * Only include alerters with these endpoint types.
     * If empty, don't filter by enpoint type.
     */
    types: AlerterEndpoint["type"][];
}
export type AlerterQuery = ResourceQuery<AlerterQuerySpecifics>;
export type BatchExecutionResponseItem = {
    status: "Ok";
    data: Update;
} | {
    status: "Err";
    data: BatchExecutionResponseItemErr;
};
export type BatchExecutionResponse = BatchExecutionResponseItem[];
export declare enum Operation {
    None = "None",
    CreateServer = "CreateServer",
    UpdateServer = "UpdateServer",
    UpdateServerKey = "UpdateServerKey",
    DeleteServer = "DeleteServer",
    RenameServer = "RenameServer",
    PruneImages = "PruneImages",
    PruneSystem = "PruneSystem",
    CreateStack = "CreateStack",
    UpdateStack = "UpdateStack",
    RenameStack = "RenameStack",
    DeleteStack = "DeleteStack",
    RefreshStackCache = "RefreshStackCache",
    PullStack = "PullStack",
    DeployStack = "DeployStack",
    StartStack = "StartStack",
    RestartStack = "RestartStack",
    StopStack = "StopStack",
    DestroyStack = "DestroyStack",
    CreateRepo = "CreateRepo",
    UpdateRepo = "UpdateRepo",
    RenameRepo = "RenameRepo",
    DeleteRepo = "DeleteRepo",
    CloneRepo = "CloneRepo",
    PullRepo = "PullRepo",
    CreateProcedure = "CreateProcedure",
    UpdateProcedure = "UpdateProcedure",
    RenameProcedure = "RenameProcedure",
    DeleteProcedure = "DeleteProcedure",
    RunProcedure = "RunProcedure",
    CancelProcedure = "CancelProcedure",
    CreateAction = "CreateAction",
    UpdateAction = "UpdateAction",
    RenameAction = "RenameAction",
    DeleteAction = "DeleteAction",
    RunAction = "RunAction",
    CancelAction = "CancelAction",
    CreateResourceSync = "CreateResourceSync",
    UpdateResourceSync = "UpdateResourceSync",
    RenameResourceSync = "RenameResourceSync",
    DeleteResourceSync = "DeleteResourceSync",
    WriteSyncContents = "WriteSyncContents",
    CommitSync = "CommitSync",
    RunSync = "RunSync",
    CreateAlerter = "CreateAlerter",
    UpdateAlerter = "UpdateAlerter",
    RenameAlerter = "RenameAlerter",
    DeleteAlerter = "DeleteAlerter",
    TestAlerter = "TestAlerter",
    SendAlert = "SendAlert",
    ClearRepoCache = "ClearRepoCache",
    BackupCoreDatabase = "BackupCoreDatabase",
    RotateAllServerKeys = "RotateAllServerKeys",
    RotateCoreKeys = "RotateCoreKeys",
    CreateVariable = "CreateVariable",
    UpdateVariableValue = "UpdateVariableValue",
    DeleteVariable = "DeleteVariable",
    CreateGitProviderAccount = "CreateGitProviderAccount",
    UpdateGitProviderAccount = "UpdateGitProviderAccount",
    DeleteGitProviderAccount = "DeleteGitProviderAccount",
    CreateDockerRegistryAccount = "CreateDockerRegistryAccount",
    UpdateDockerRegistryAccount = "UpdateDockerRegistryAccount",
    DeleteDockerRegistryAccount = "DeleteDockerRegistryAccount"
}
/** Represents the output of some command being run */
export interface Log {
    /** A label for the log */
    stage: string;
    /** The command which was executed */
    command: string;
    /** The output of the command in the standard channel */
    stdout: string;
    /** The output of the command in the error channel */
    stderr: string;
    /** Whether the command run was successful */
    success: boolean;
    /** The start time of the command execution */
    start_ts: I64;
    /** The end time of the command execution */
    end_ts: I64;
}
/** An update's status */
export declare enum UpdateStatus {
    /** The run is in the system but hasn't started yet */
    Queued = "Queued",
    /** The run is currently running */
    InProgress = "InProgress",
    /** The run is complete */
    Complete = "Complete"
}
export interface Version {
    major: number;
    minor: number;
    patch: number;
}
/** Represents an action performed by Komodo. */
export interface Update {
    /**
     * The Mongo ID of the update.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of serialized Update) }`
     */
    _id?: MongoId;
    /** The operation performed */
    operation: Operation;
    /** The time the operation started */
    start_ts: I64;
    /** Whether the operation was successful */
    success: boolean;
    /**
     * The user id that triggered the update.
     *
     * Also can take these values for operations triggered automatically:
     * - `Procedure`: The operation was triggered as part of a procedure run
     * - `Github`: The operation was triggered by a github webhook
     * - `Auto Redeploy`: The operation (always `Deploy`) was triggered by an attached build finishing.
     */
    operator: string;
    /** The target resource to which this update refers */
    target: ResourceTarget;
    /** Logs produced as the operation is performed */
    logs: Log[];
    /** The time the operation completed. */
    end_ts?: I64;
    /**
     * The status of the update
     * - `Queued`
     * - `InProgress`
     * - `Complete`
     */
    status: UpdateStatus;
    /** An optional version on the update, ie build version or deployed version. */
    version?: Version;
    /** An optional commit hash associated with the update, ie cloned hash or deployed hash. */
    commit_hash?: string;
    /** Some unstructured, operation specific data. Not for general usage. */
    other_data?: string;
    /** If the update is for resource config update, give the previous toml contents */
    prev_toml?: string;
    /** If the update is for resource config update, give the current (at time of Update) toml contents */
    current_toml?: string;
}
export type BoxUpdate = Update;
/** A wrapper for all Komodo exections. */
export type Execution = 
/** The "null" execution. Does nothing. */
{
    type: "None";
    params: NoData;
}
/** Deploy the target stack. (alias: `stack`, `st`) */
 | {
    type: "DeployStack";
    params: DeployStack;
} | {
    type: "BatchDeployStack";
    params: BatchDeployStack;
} | {
    type: "DeployStackIfChanged";
    params: DeployStackIfChanged;
} | {
    type: "BatchDeployStackIfChanged";
    params: BatchDeployStackIfChanged;
} | {
    type: "PullStack";
    params: PullStack;
} | {
    type: "BatchPullStack";
    params: BatchPullStack;
} | {
    type: "StartStack";
    params: StartStack;
} | {
    type: "RestartStack";
    params: RestartStack;
} | {
    type: "StopStack";
    params: StopStack;
} | {
    type: "DestroyStack";
    params: DestroyStack;
} | {
    type: "BatchDestroyStack";
    params: BatchDestroyStack;
}
/** Clone the target repo */
 | {
    type: "CloneRepo";
    params: CloneRepo;
} | {
    type: "BatchCloneRepo";
    params: BatchCloneRepo;
} | {
    type: "PullRepo";
    params: PullRepo;
} | {
    type: "BatchPullRepo";
    params: BatchPullRepo;
}
/** Run the target procedure. (alias: `procedure`, `pr`) */
 | {
    type: "RunProcedure";
    params: RunProcedure;
} | {
    type: "BatchRunProcedure";
    params: BatchRunProcedure;
} | {
    type: "CancelProcedure";
    params: CancelProcedure;
}
/** Run the target action. (alias: `action`, `ac`) */
 | {
    type: "RunAction";
    params: RunAction;
} | {
    type: "BatchRunAction";
    params: BatchRunAction;
} | {
    type: "CancelAction";
    params: CancelAction;
}
/** Execute a Resource Sync. (alias: `sync`) */
 | {
    type: "RunSync";
    params: RunSync;
}
/** Commit a Resource Sync. (alias: `commit`) */
 | {
    type: "CommitSync";
    params: CommitSync;
} | {
    type: "TestAlerter";
    params: TestAlerter;
} | {
    type: "SendAlert";
    params: SendAlert;
} | {
    type: "PruneImages";
    params: PruneImages;
} | {
    type: "PruneSystem";
    params: PruneSystem;
} | {
    type: "ClearRepoCache";
    params: ClearRepoCache;
} | {
    type: "BackupCoreDatabase";
    params: BackupCoreDatabase;
} | {
    type: "RotateAllServerKeys";
    params: RotateAllServerKeys;
} | {
    type: "RotateCoreKeys";
    params: RotateCoreKeys;
} | {
    type: "Sleep";
    params: Sleep;
};
/** Allows to enable / disabled procedures in the sequence / parallel vec on the fly */
export interface EnabledExecution {
    /** The execution request to run. */
    execution: Execution;
    /** Whether the execution is enabled to run in the procedure. */
    enabled: boolean;
}
/** A single stage of a procedure. Runs a list of executions in parallel. */
export interface ProcedureStage {
    /** A name for the procedure */
    name: string;
    /** Whether the stage should be run as part of the procedure. */
    enabled: boolean;
    /** The executions in the stage */
    executions?: EnabledExecution[];
}
/** Config for the [Procedure] */
export interface ProcedureConfig {
    /** The stages to be run by the procedure. */
    stages?: ProcedureStage[];
    /** Choose whether to specify schedule as regular CRON, or using the english to CRON parser. */
    schedule_format?: ScheduleFormat;
    /**
     * Optionally provide a schedule for the procedure to run on.
     *
     * There are 2 ways to specify a schedule:
     *
     * 1. Regular CRON expression:
     *
     * (second, minute, hour, day, month, day-of-week)
     * ```text
     * 0 0 0 1,15 * ?
     * ```
     *
     * 2. "English" expression via [english-to-cron](https://crates.io/crates/english-to-cron):
     *
     * ```text
     * at midnight on the 1st and 15th of the month
     * ```
     */
    schedule?: string;
    /**
     * Whether schedule is enabled if one is provided.
     * Can be used to temporarily disable the schedule.
     */
    schedule_enabled: boolean;
    /**
     * Optional. A TZ Identifier. If not provided, will use Core local timezone.
     * https://en.wikipedia.org/wiki/List_of_tz_database_time_zones.
     */
    schedule_timezone?: string;
    /** Whether to send alerts when the schedule was run. */
    schedule_alert: boolean;
    /** Whether to send alerts when this procedure fails. */
    failure_alert: boolean;
    /** Whether incoming webhooks actually trigger action. */
    webhook_enabled: boolean;
    /**
     * Optionally provide an alternate webhook secret for this procedure.
     * If its an empty string, use the default secret from the config.
     */
    webhook_secret?: string;
}
/**
 * Procedures run a series of stages sequentially, where
 * each stage runs executions in parallel.
 */
export type Procedure = Resource<ProcedureConfig, undefined>;
export type CopyProcedureResponse = Procedure;
/**
 * ⚠️ DO NOT USE DIRECTLY
 * This is a copy of [mogh_auth_client::api::manage::CreateApiKeyResponse] for local typeshare.
 * Use the one from mogh auth instead.
 */
export interface CreateApiKeyResponse {
    key: string;
    secret: string;
}
export type CreateApiKeyForServiceUserResponse = CreateApiKeyResponse;
/**
 * Configuration to access private git repos from various git providers.
 * Note. Cannot create two accounts with the same domain and username.
 */
export interface GitProviderAccount {
    /**
     * The Mongo ID of the git provider account.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of serialized User) }`
     */
    _id?: MongoId;
    /**
     * The domain of the provider.
     *
     * For git, this cannot include the protocol eg 'http://',
     * which is controlled with 'https' field.
     */
    domain: string;
    /** Whether git provider is accessed over http or https. */
    https: boolean;
    /** The account username */
    username?: string;
    /**
     * The token in plain text on the db.
     * If the database / host can be accessed this is insecure.
     */
    token?: string;
}
export type CreateGitProviderAccountResponse = GitProviderAccount;
/** Configuration to access private image repositories on various registries. */
export interface ImageRegistryAccount {
    /**
     * The Mongo ID of the docker registry account.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of ImageRegistryAccount) }`
     */
    _id?: MongoId;
    /**
     * The domain of the provider.
     *
     * For docker registry, this can include 'http://...',
     * however this is not recommended and won't work unless "insecure registries" are enabled
     * on your hosts. See <https://docs.docker.com/reference/cli/dockerd/#insecure-registries>.
     */
    domain: string;
    /** The account username */
    username?: string;
    /**
     * The token in plain text on the db.
     * If the database / host can be accessed this is insecure.
     */
    token?: string;
}
export type CreateImageRegistryAccountResponse = ImageRegistryAccount;
export type UserConfig = 
/** User that logs in with username / password */
{
    type: "Local";
    data: {
        password: string;
    };
}
/** User that logs in via Oidc provider */
 | {
    type: "Oidc";
    data: {
        provider: string;
        user_id: string;
    };
}
/** Non-human managed user, can have it's own permissions / api keys */
 | {
    type: "Service";
    data: {
        description: string;
    };
};
export type LinkedLoginsMap = Record<UserConfig["type"], UserConfig>;
export interface UserTotpConfig {
    /** TOTP shared secret, encrypted */
    secret: string;
    /** Unix timestamp in milliseconds when secret confirmed */
    confirmed_at: I64;
    /** Hashed recovery codes. */
    recovery_codes: string[];
}
export type JsonValue = any;
export interface UserPasskeyConfig {
    /** Passkey config for 2fa. The exact schema is not public. */
    passkey?: JsonValue;
    /** Unix timestamp in milliseconds when key created */
    created_at: I64;
}
export interface User {
    /**
     * The Mongo ID of the User.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of User schema) }`
     */
    _id?: MongoId;
    /** The globally unique username for the user. */
    username: string;
    /** Whether user is enabled / able to access the api. */
    enabled?: boolean;
    /** Can give / take other users admin priviledges. */
    super_admin?: boolean;
    /** Whether the user has global admin permissions. */
    admin?: boolean;
    /** Whether the user has permission to create servers. */
    create_server_permissions?: boolean;
    /** Whether the user has permission to create builds */
    create_build_permissions?: boolean;
    /** The primary user login. */
    config: UserConfig;
    /**
     * Additional linked login methods.
     * May not contain 'Service' type config.
     */
    linked_logins?: LinkedLoginsMap;
    /** TOTP 2fa credentials */
    totp?: UserTotpConfig;
    /** WebAuthn Passkey 2fa credentials */
    passkey?: UserPasskeyConfig;
    /** Allow external / third party logins to skip 2fa. */
    external_skip_2fa: boolean;
    /** When the user last opened updates dropdown. */
    last_update_view?: I64;
    /** Recently viewed ids */
    recents?: Record<ResourceTarget["type"], string[]>;
    /** Give the user elevated permissions on all resources of a certain type */
    all?: Record<ResourceTarget["type"], PermissionLevelAndSpecifics | PermissionLevel>;
    updated_at?: I64;
}
export type CreateLocalUserResponse = User;
export type CreateProcedureResponse = Procedure;
export type CreateServiceUserResponse = User;
export type DeleteApiKeyForServiceUserResponse = NoData;
export type DeleteGitProviderAccountResponse = GitProviderAccount;
export type DeleteImageRegistryAccountResponse = ImageRegistryAccount;
/**
 * An public key used to authenticate new Periphery -> Core connections
 * to join Komodo as a newly created Server.
 *
 * Server onboarding keys correspond to private / public key pairs.
 * While the public key is stored, the private key will only be returned to the user,
 * The private key will not be stored or available afterwards, just like the api key "secret".
 */
export interface OnboardingKey {
    /** Unique public key associated the creation private key. */
    public_key: string;
    /** Disable the onboarding key when not in use. */
    enabled?: boolean;
    /** Expiry of key, or 0 if never expires */
    expires?: I64;
    /** Name associated with the api key for management */
    name?: string;
    /** The [Server](crate::entities::server::Server) ids onboarded by this Creation Key */
    onboarded?: string[];
    /** Timestamp of key creation */
    created_at?: I64;
    /** Default tags to give to Servers created with this key. */
    tags?: string[];
    /**
     * Allows the Onboarding Key to be used to:
     *
     * 1. Enable a disabled Server
     * 2. Remove Server 'address' configuration, allowing Periphery -> Core connection.
     * 3. Update existing Server's public keys.
     */
    privileged?: boolean;
    /**
     * Optional. If specified, copy this Server config when initializing
     * the Server.
     */
    copy_server?: string;
}
export type DeleteOnboardingKeyResponse = OnboardingKey;
export type DeleteProcedureResponse = Procedure;
export type DeleteUserResponse = User;
/** Response containing pretty formatted toml contents. */
export interface TomlResponse {
    toml: string;
}
export type ExportAllResourcesToTomlResponse = TomlResponse;
export type ExportResourcesToTomlResponse = TomlResponse;
export type FindUserResponse = User;
export interface ActionActionState {
    /** Number of instances of the Action currently running */
    running: number;
}
export type GetActionActionStateResponse = ActionActionState;
export type GetActionResponse = Action;
/** Severity level of problem. */
export declare enum SeverityLevel {
    /**
     * No problem.
     *
     * Aliases: ok, low, l
     */
    Ok = "OK",
    /**
     * Problem is imminent.
     *
     * Aliases: warning, w, medium, m
     */
    Warning = "WARNING",
    /**
     * Problem fully realized.
     *
     * Aliases: critical, c, high, h
     */
    Critical = "CRITICAL"
}
/** The variants of data related to the alert. */
export type AlertData = 
/** A null alert */
{
    type: "None";
    data: {};
}
/**
 * The user triggered a test of the
 * Alerter configuration.
 */
 | {
    type: "Test";
    data: {
        /** The id of the alerter */
        id: string;
        /** The name of the alerter */
        name: string;
    };
}
/**
 * A server could not be reached.
 * A server could not be reached.
 */
 | {
    type: "ServerUnreachable";
    data: {
        /** The id of the server */
        id: string;
        /** The name of the server */
        name: string;
        /** The region of the server */
        region?: string;
        /** The error data */
        err?: _Serror;
    };
}
/** A server has high CPU usage. */
 | {
    type: "ServerCpu";
    data: {
        /** The id of the server */
        id: string;
        /** The name of the server */
        name: string;
        /** The region of the server */
        region?: string;
        /** The cpu usage percentage */
        percentage: number;
    };
}
/** A server has high memory usage. */
 | {
    type: "ServerMem";
    data: {
        /** The id of the server */
        id: string;
        /** The name of the server */
        name: string;
        /** The region of the server */
        region?: string;
        /** The used memory */
        used_gb: number;
        /** The total memory */
        total_gb: number;
    };
}
/** A server has high disk usage. */
 | {
    type: "ServerDisk";
    data: {
        /** The id of the server */
        id: string;
        /** The name of the server */
        name: string;
        /** The region of the server */
        region?: string;
        /** The mount path of the disk */
        path: string;
        /** The used portion of the disk in GB */
        used_gb: number;
        /** The total size of the disk in GB */
        total_gb: number;
    };
}
/** A server has a version mismatch with the core. */
 | {
    type: "ServerVersionMismatch";
    data: {
        /** The id of the server */
        id: string;
        /** The name of the server */
        name: string;
        /** The region of the server */
        region?: string;
        /** The actual server version */
        server_version: string;
        /** The core version */
        core_version: string;
    };
}
/**
 * A server's agent has failed to list its podman containers for
 * several minutes. Stack states on the server are stale until it
 * lists them again.
 */
 | {
    type: "ServerPodmanUnresponsive";
    data: {
        /** The id of the server */
        id: string;
        /** The name of the server */
        name: string;
        /** The region of the server */
        region?: string;
        /** When the current run of failed listings started (unix ms) */
        since: I64;
    };
}
/** A stack's state has changed unexpectedly. */
 | {
    type: "StackStateChange";
    data: {
        /** The id of the stack */
        id: string;
        /** The name of the stack */
        name: string;
        /** The server id of server that the stack is on */
        server_id?: string;
        /** The server name */
        server_name?: string;
        /** The previous stack state */
        from: StackState;
        /** The current stack state */
        to: StackState;
    };
}
/** A resource sync has pending updates */
 | {
    type: "ResourceSyncPendingUpdates";
    data: {
        /** The id of the resource sync */
        id: string;
        /** The name of the resource sync */
        name: string;
    };
}
/**
 * A build has failed
 * A procedure has failed
 */
 | {
    type: "ProcedureFailed";
    data: {
        /** The id of the procedure */
        id: string;
        /** The name of the procedure */
        name: string;
    };
}
/** An action has failed */
 | {
    type: "ActionFailed";
    data: {
        /** The id of the action */
        id: string;
        /** The name of the action */
        name: string;
    };
}
/** A schedule was run */
 | {
    type: "ScheduleRun";
    data: {
        /** Procedure or Action */
        resource_type: ResourceTarget["type"];
        /** The resource id */
        id: string;
        /** The resource name */
        name: string;
    };
}
/**
 * Custom header / body.
 * Produced using `/execute/SendAlert`
 */
 | {
    type: "Custom";
    data: {
        /** The alert message. */
        message: string;
        /** Message details. May be empty string. */
        details?: string;
    };
};
/** Representation of an alert in the system. */
export interface Alert {
    /**
     * The Mongo ID of the alert.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of serialized Alert) }`
     */
    _id?: MongoId;
    /** Unix timestamp in milliseconds the alert was opened */
    ts: I64;
    /** Whether the alert is already resolved */
    resolved: boolean;
    /** The severity of the alert */
    level: SeverityLevel;
    /** The target of the alert */
    target: ResourceTarget;
    /** The data attached to the alert */
    data: AlertData;
    /** The timestamp of alert resolution */
    resolved_ts?: I64;
}
export type GetAlertResponse = Alert;
export type GetAlerterResponse = Alerter;
export type GetContainerLogResponse = Log;
export type GetGitProviderAccountResponse = GitProviderAccount;
export type GetImageRegistryAccountResponse = ImageRegistryAccount;
export declare enum Timelength {
    /** `1-sec` */
    OneSecond = "1-sec",
    /** `1-sec` */
    TwoSeconds = "2-sec",
    /** `1-sec` */
    ThreeSeconds = "3-sec",
    /** `5-sec` */
    FiveSeconds = "5-sec",
    /** `10-sec` */
    TenSeconds = "10-sec",
    /** `15-sec` */
    FifteenSeconds = "15-sec",
    /** `30-sec` */
    ThirtySeconds = "30-sec",
    /** `1-min` */
    OneMinute = "1-min",
    /** `2-min` */
    TwoMinutes = "2-min",
    /** `3-min` */
    ThreeMinutes = "3-min",
    /** `5-min` */
    FiveMinutes = "5-min",
    /** `10-min` */
    TenMinutes = "10-min",
    /** `15-min` */
    FifteenMinutes = "15-min",
    /** `30-min` */
    ThirtyMinutes = "30-min",
    /** `1-hr` */
    OneHour = "1-hr",
    /** `2-hr` */
    TwoHours = "2-hr",
    /** `3-hr` */
    ThreeHours = "3-hr",
    /** `6-hr` */
    SixHours = "6-hr",
    /** `8-hr` */
    EightHours = "8-hr",
    /** `12-hr` */
    TwelveHours = "12-hr",
    /** `1-day` */
    OneDay = "1-day",
    /** `2-day` */
    TwoDays = "2-day",
    /** `3-day` */
    ThreeDays = "3-day",
    /** `1-wk` */
    OneWeek = "1-wk",
    /** `2-wk` */
    TwoWeeks = "2-wk",
    /** `30-day` */
    ThirtyDays = "30-day"
}
/** Info about Periphery configuration */
export interface PeripheryInformation {
    /** The Periphery version. */
    version: string;
    /** The public key of Periphery */
    public_key: string;
    /** The rate the system stats are being polled from the system */
    stats_polling_rate: Timelength;
    /** Whether Periphery is successfully talking to podman. */
    podman_connected: boolean;
    /** The host public ip, if it can be resolved. */
    public_ip?: string;
    /**
     * Whether the agent runs as a user other than root, deploying that
     * user's rootless quadlets.
     */
    rootless?: boolean;
    /** The user the agent runs as. */
    user?: string;
    /** Whether the agent only deploys commits signed for its host. */
    signed_deploys?: boolean;
}
export type GetPeripheryInformationResponse = PeripheryInformation;
export type GetPermissionResponse = PermissionLevelAndSpecifics;
export interface ProcedureActionState {
    running: boolean;
}
export type GetProcedureActionStateResponse = ProcedureActionState;
export type GetProcedureResponse = Procedure;
export interface RepoActionState {
    /** Whether Repo currently cloning on the attached Server */
    cloning: boolean;
    /** Whether Repo currently pulling on the attached Server */
    pulling: boolean;
    /** Whether Repo currently renaming. */
    renaming: boolean;
}
export type GetRepoActionStateResponse = RepoActionState;
export interface SystemCommand {
    path?: string;
    command?: string;
    shell_mode?: boolean;
}
export interface RepoConfig {
    /** The server to clone the repo on. */
    server_id?: string;
    /** The git provider domain. Default: github.com */
    git_provider: string;
    /**
     * Whether to use https to clone the repo (versus http). Default: true
     *
     * Note. Komodo does not currently support cloning repos via ssh.
     */
    git_https: boolean;
    /**
     * The git account used to access private repos.
     * Passing empty string can only clone public repos.
     *
     * Note. A token for the account must be available in the core config or the builder server's periphery config
     * for the configured git provider.
     */
    git_account?: string;
    /** The github repo to clone. */
    repo?: string;
    /** The repo branch. */
    branch: string;
    /** Optionally set a specific commit hash. */
    commit?: string;
    /**
     * Explicitly specify the folder to clone the repo in.
     * - If absolute (has leading '/')
     * - Used directly as the path
     * - If relative
     * - Taken relative to Periphery `repo_dir` (ie `${root_directory}/repos`)
     */
    path?: string;
    /** Whether incoming webhooks actually trigger action. */
    webhook_enabled: boolean;
    /**
     * Optionally provide an alternate webhook secret for this repo.
     * If its an empty string, use the default secret from the config.
     */
    webhook_secret?: string;
    /**
     * Command to be run after the repo is cloned.
     * The path is relative to the root of the repo.
     */
    on_clone?: SystemCommand;
    /**
     * Command to be run after the repo is pulled.
     * The path is relative to the root of the repo.
     */
    on_pull?: SystemCommand;
    /** Configure quick links that are displayed in the resource header */
    links?: string[];
    /**
     * The environment variables passed to the compose file.
     * They will be written to path defined in env_file_path,
     * which is given relative to the run directory.
     *
     * If it is empty, no file will be written.
     */
    environment?: string;
    /**
     * The name of the written environment file before `docker compose up`.
     * Relative to the repo root.
     * Default: .env
     */
    env_file_path: string;
    /** Whether to skip secret interpolation into the repo environment variable file. */
    skip_secret_interp?: boolean;
}
export interface RepoInfo {
    /** When repo was last pulled */
    last_pulled_at?: I64;
    /** Latest remote short commit hash, or null. */
    latest_hash?: string;
    /** Latest remote commit message, or null */
    latest_message?: string;
}
export type Repo = Resource<RepoConfig, RepoInfo>;
export type GetRepoResponse = Repo;
export interface ResourceSyncActionState {
    /** Whether sync currently syncing */
    syncing: boolean;
}
export type GetResourceSyncActionStateResponse = ResourceSyncActionState;
/** The sync configuration. */
export interface ResourceSyncConfig {
    /** Choose a Komodo Repo (Resource) to source the sync files. */
    linked_repo?: string;
    /** The git provider domain. Default: github.com */
    git_provider: string;
    /**
     * Whether to use https to clone the repo (versus http). Default: true
     *
     * Note. Komodo does not currently support cloning repos via ssh.
     */
    git_https: boolean;
    /** The Github repo used as the source of the build. */
    repo?: string;
    /** The branch of the repo. */
    branch: string;
    /** Optionally set a specific commit hash. */
    commit?: string;
    /**
     * The git account used to access private repos.
     * Passing empty string can only clone public repos.
     *
     * Note. A token for the account must be available in the core config or the builder server's periphery config
     * for the configured git provider.
     */
    git_account?: string;
    /** Whether incoming webhooks actually trigger action. */
    webhook_enabled: boolean;
    /**
     * Optionally provide an alternate webhook secret for this sync.
     * If its an empty string, use the default secret from the config.
     */
    webhook_secret?: string;
    /**
     * Files are available on the Komodo Core host.
     * Specify the file / folder with [ResourceSyncConfig::resource_path].
     */
    files_on_host?: boolean;
    /**
     * The path of the resource file(s) to sync.
     * - If Files on Host, this is relative to the configured `sync_directory` in core config.
     * - If Git Repo based, this is relative to the root of the repo.
     * Can be a specific file, or a directory containing multiple files / folders.
     * See [https://komo.do/docs/sync-resources](https://komo.do/docs/sync-resources) for more information.
     */
    resource_path?: string[];
    /**
     * Enable "pushes" to the file,
     * which exports resources matching tags to single file.
     * - If using `files_on_host`, it is stored in the file_contents, which must point to a .toml file path (it will be created if it doesn't exist).
     * - If using `file_contents`, it is stored in the database.
     * When using this, "delete" mode is always enabled.
     */
    managed?: boolean;
    /**
     * Whether sync should delete resources
     * not declared in the resource files
     */
    delete?: boolean;
    /**
     * Whether sync should include resources.
     * Default: true
     */
    include_resources: boolean;
    /**
     * When using `managed` resource sync, will only export resources
     * matching all of the given tags. If none, will match all resources.
     */
    match_tags?: string[];
    /** Whether sync should include user groups. */
    include_user_groups?: boolean;
    /**
     * Whether sync should send alert when it enters Pending state.
     * Default: true
     */
    pending_alert: boolean;
    /** Manage the file contents in the UI. */
    file_contents?: string;
}
export type DiffData = 
/** Resource will be created */
{
    type: "Create";
    data: {
        /** The name of resource to create */
        name?: string;
        /** The proposed resource to create in TOML */
        proposed: string;
    };
} | {
    type: "Update";
    data: {
        /** The proposed TOML */
        proposed: string;
        /** The current TOML */
        current: string;
    };
} | {
    type: "Delete";
    data: {
        /** The current TOML of the resource to delete */
        current: string;
    };
};
export interface ResourceDiff {
    /**
     * The resource target.
     * The target id will be empty if "Create" ResourceDiffType.
     */
    target: ResourceTarget;
    /** The data associated with the diff. */
    data: DiffData;
}
export interface SyncDeployTarget {
    target: ResourceTarget;
    reason: string;
    after: ResourceTarget[];
}
export interface SyncFileContents {
    /** The base resource path. */
    resource_path?: string;
    /** The path of the file / error path relative to the resource path. */
    path: string;
    /** The contents of the file */
    contents: string;
}
export interface ResourceSyncInfo {
    /** Unix timestamp of last applied sync */
    last_sync_ts?: I64;
    /** Short commit hash of last applied sync */
    last_sync_hash?: string;
    /** Commit message of last applied sync */
    last_sync_message?: string;
    /** The list of pending updates to resources */
    resource_updates?: ResourceDiff[];
    /** The list of pending updates to user groups */
    user_group_updates?: DiffData[];
    /** The list of pending deploys to resources. */
    pending_deploys?: SyncDeployTarget[];
    /** If there is an error, it will be stored here */
    pending_error?: string;
    /** If there is an getting pending deploys, it will be stored here */
    pending_deploy_error?: string;
    /** The commit hash which produced these pending updates. */
    pending_hash?: string;
    /** The commit message which produced these pending updates. */
    pending_message?: string;
    /** The current sync files */
    remote_contents?: SyncFileContents[];
    /** Any read errors in files by path */
    remote_errors?: SyncFileContents[];
}
export type ResourceSync = Resource<ResourceSyncConfig, ResourceSyncInfo>;
export type GetResourceSyncResponse = ResourceSync;
/** Current pending actions on the server. */
export interface ServerActionState {
    /** Server currently pruning images */
    pruning_images: boolean;
    /** Server currently pruning system */
    pruning_system: boolean;
}
export type GetServerActionStateResponse = ServerActionState;
/** Server configuration. */
export interface ServerConfig {
    /** The address to use with links for containers on the server. */
    external_address?: string;
    /** An optional region label */
    region?: string;
    /**
     * Whether a server is enabled.
     * If a server is disabled,
     * you won't be able to perform any actions on it or see deployment's status.
     * Default: false
     */
    enabled: boolean;
    /**
     * Whether to automatically rotate Server keys when
     * RotateAllServerKeys is called.
     * Default: true
     */
    auto_rotate_keys: boolean;
    /**
     * Sometimes the system stats reports a mount path that is not desired.
     * Use this field to filter it out from the report.
     */
    ignore_mounts?: string[];
    /**
     * Whether to remove, once a day, the images no container uses and no
     * installed quadlet unit names (see `PruneImages`). Each server prunes
     * at its own fixed time between 00:00 and 01:00 UTC.
     * default: true
     */
    auto_prune: boolean;
    /** Configure quick links that are displayed in the resource header */
    links?: string[];
    /**
     * Whether to monitor any server stats beyond passing health check.
     * default: true
     */
    stats_monitoring: boolean;
    /** Whether to send alerts about the servers reachability */
    send_unreachable_alerts: boolean;
    /** Whether to send alerts about the servers CPU status */
    send_cpu_alerts: boolean;
    /** Whether to send alerts about the servers MEM status */
    send_mem_alerts: boolean;
    /** Whether to send alerts about the servers DISK status */
    send_disk_alerts: boolean;
    /** Whether to send alerts about the servers version mismatch with core */
    send_version_mismatch_alerts: boolean;
    /** The percentage threshhold which triggers WARNING state for CPU. */
    cpu_warning: number;
    /** The percentage threshhold which triggers CRITICAL state for CPU. */
    cpu_critical: number;
    /** The percentage threshhold which triggers WARNING state for MEM. */
    mem_warning: number;
    /** The percentage threshhold which triggers CRITICAL state for MEM. */
    mem_critical: number;
    /** The percentage threshhold which triggers WARNING state for DISK. */
    disk_warning: number;
    /** The percentage threshhold which triggers CRITICAL state for DISK. */
    disk_critical: number;
    /** Scheduled maintenance windows during which alerts will be suppressed. */
    maintenance_windows?: MaintenanceWindow[];
}
export interface ServerInfo {
    /**
     * If a Periphery fails to authenticate to Core
     * for a disconnected server with invalid Periphery public key,
     * it will be stored here to accept the connection later on.
     */
    attempted_public_key?: string;
    /**
     * The expected public key associated with
     * private key of the periphery agent.
     */
    public_key?: string;
    /** The hostname the agent last reported. */
    host_name?: string;
    /**
     * The user the agent last reported running as, if rootless.
     * Empty for a root agent.
     */
    rootless_user?: string;
    /** Whether the agent last reported that it only takes signed deploys. */
    signed_deploys?: boolean;
}
export type Server = Resource<ServerConfig, ServerInfo>;
export type GetServerResponse = Server;
export interface StackActionState {
    pulling: boolean;
    deploying: boolean;
    starting: boolean;
    restarting: boolean;
    stopping: boolean;
    destroying: boolean;
}
export type GetStackActionStateResponse = StackActionState;
export type GetStackLogResponse = Log;
/** The quadlet stack configuration. */
export interface StackConfig {
    /** The Server to deploy the Stack on. */
    server_id?: string;
    /** Configure quick links that are displayed in the resource header */
    links?: string[];
    /**
     * Whether to `podman pull` the images of every container unit
     * before restarting units. Ensures latest images are deployed
     * while minimizing downtime.
     */
    auto_pull: boolean;
    /** Whether to skip variable / secret interpolation into the stack files. */
    skip_secret_interp?: boolean;
    /**
     * The secret store collection this stack reads secrets from.
     * Required if any file in the stack references a secret.
     * A stack that references a secret without naming a collection fails at sync.
     */
    secrets_collection?: string;
    /** Choose a Repo (Resource) to source the quadlet files. */
    linked_repo?: string;
    /** The git provider domain. Default: github.com */
    git_provider: string;
    /** Whether to use https to clone the repo (versus http). Default: true */
    git_https: boolean;
    /**
     * The git account used to access private repos.
     * Passing empty string can only clone public repos.
     */
    git_account?: string;
    /**
     * The repo used as the source of the stack.
     * {namespace}/{repo_name}
     */
    repo?: string;
    /** The branch of the repo. */
    branch: string;
    /** Optionally set a specific commit hash. */
    commit?: string;
    /** Optionally set a specific clone path */
    clone_path?: string;
    /**
     * By default, the Stack will `git pull` the repo after it is first cloned.
     * If this option is enabled, the repo folder will be deleted and recloned instead.
     */
    reclone?: boolean;
    /** Whether incoming webhooks actually trigger action. */
    webhook_enabled: boolean;
    /**
     * Optionally provide an alternate webhook secret for this stack.
     * If its an empty string, use the default secret from the config.
     */
    webhook_secret?: string;
    /**
     * By default, the Stack will `DeployStackIfChanged`.
     * If this option is enabled, will always run `DeployStack` without diffing.
     */
    webhook_force_deploy?: boolean;
    /**
     * The directory inside the repo holding the quadlet unit files.
     * Relative to the repo root.
     */
    run_directory?: string;
    /** Whether to send StackStateChange alerts for this stack. */
    send_alerts: boolean;
    /** Used with `registry_account` to `podman login` before pulling images. */
    registry_provider?: string;
    /** Used with `registry_provider` to `podman login` before pulling images. */
    registry_account?: string;
    /** The optional command to run before the Stack is deployed. */
    pre_deploy?: SystemCommand;
    /** The optional command to run after the Stack is deployed. */
    post_deploy?: SystemCommand;
    /**
     * Ignore certain units when checking the stack status.
     * For example, an init container might be exited, but the
     * stack should be healthy. Give the unit file name, eg `init.container`.
     */
    ignore_units?: string[];
}
export interface FileContents {
    /** The path to the file */
    path: string;
    /** The contents of the file */
    contents: string;
}
/** The kind of quadlet unit, by file extension. */
export declare enum QuadletKind {
    Container = "container",
    Pod = "pod",
    Network = "network",
    Volume = "volume",
    Build = "build",
    Image = "image",
    Kube = "kube"
}
/** A quadlet unit belonging to a Stack. */
export interface QuadletUnit {
    /** The unit file name, relative to the stack directory. Eg `web.container`. */
    file: string;
    /** The kind of unit */
    kind: QuadletKind;
    /** The systemd service name quadlet generates. Eg `web.service`, `db-pod.service`. */
    service: string;
    /**
     * The podman object name (container / pod / network / volume name).
     * Quadlet defaults this to `systemd-{stem}` unless overridden in the unit.
     */
    name: string;
    /** For container units, the `Image=`. */
    image?: string;
    /** For container units, the `Pod=` reference, if any (eg `db.pod`). */
    pod?: string;
    /**
     * `Type=oneshot` without `RemainAfterExit=yes`: runs and exits, like a
     * backup a timer starts. A deploy doesn't start it unless named.
     */
    runs_and_exits?: boolean;
    /**
     * For `.build` units, every `ImageTag=`, in order. `name` is the first,
     * or `localhost/{stem}` when there is none.
     */
    tags?: string[];
}
export interface StackInfo {
    /** Deployed short commit hash, or null. */
    deployed_hash?: string;
    /** Deployed commit message, or null. */
    deployed_message?: string;
    /**
     * Hash over the deployed file contents and the resolved secret values.
     * Used by `DeployStackIfChanged` to decide whether a redeploy is needed.
     * Secret values themselves are never stored, only their hash contributes.
     */
    deployed_contents_hash?: string;
    /**
     * The deployed file contents (with secret references unresolved).
     * This is updated whenever the stack is successfully deployed.
     */
    deployed_contents?: FileContents[];
    /**
     * The deployed quadlet units.
     * This is updated whenever the stack is successfully deployed.
     */
    deployed_units?: QuadletUnit[];
    /**
     * The latest quadlet units, parsed from the latest remote contents.
     * This is updated whenever the stack cache refreshes.
     */
    latest_units?: QuadletUnit[];
    /**
     * The latest file contents in the stack directory (secret references unresolved).
     * This is updated whenever the stack cache refreshes.
     */
    remote_contents?: FileContents[];
    /** If there was an error in getting the remote contents, it will be here. */
    remote_errors?: FileContents[];
    /** Latest commit hash, or null */
    latest_hash?: string;
    /** Latest commit message, or null */
    latest_message?: string;
    /**
     * Set while the latest files wait for a signature, on a Server that
     * only takes signed deploys. It is what `quomodo-sign` takes to sign
     * them. This is updated whenever the stack cache refreshes.
     */
    awaiting_signature?: string;
    /**
     * Short hash of the signed commit while it is not the deployed one, on
     * a Server that only takes signed deploys. It can be an older commit
     * than the latest. This is updated whenever the stack cache refreshes.
     */
    signed_hash?: string;
    /**
     * Hash over the deployed files, binary ones included, if the last deploy
     * was a signed one, or null.
     */
    deployed_files_hash?: string;
}
/**
 * A Stack is a directory of podman quadlet unit files
 * (`.container`, `.pod`, `.network`, `.volume`, `.build`, `.image`, `.kube`)
 * plus any config files they reference, sourced from a git repo.
 */
export type Stack = Resource<StackConfig, StackInfo>;
export type GetStackResponse = Stack;
/** System information of a server */
export interface SystemInformation {
    /** The system name */
    name?: string;
    /** The system long os version */
    os?: string;
    /** System's kernel version */
    kernel?: string;
    /** Physical core count */
    core_count?: number;
    /** Logical core count. */
    logical_core_count?: number;
    /** System hostname based off DNS */
    host_name?: string;
    /** The CPU's brand */
    cpu_brand?: string;
    /** CPU architecture (eg. x86_64, aarch64, arm64) */
    cpu_arch?: string;
}
export type GetSystemInformationResponse = SystemInformation;
export interface SystemLoadAverage {
    /** 1m load average */
    one: number;
    /** 5m load average */
    five: number;
    /** 15m load average */
    fifteen: number;
}
/** Info for a single disk mounted on the system. */
export interface SingleDiskUsage {
    /** The mount point of the disk */
    mount: string;
    /** Detected file system */
    file_system: string;
    /** Used portion of the disk in GB */
    used_gb: number;
    /** Total size of the disk in GB */
    total_gb: number;
}
/** Realtime system stats data. */
export interface SystemStats {
    /** Cpu usage percentage */
    cpu_perc: number;
    /** Load average (1m, 5m, 15m) */
    load_average?: SystemLoadAverage;
    /**
     * [1.15.9+]
     * Free memory in GB.
     * This is really the 'Free' memory, not the 'Available' memory.
     * It may be different than mem_total_gb - mem_used_gb.
     */
    mem_free_gb?: number;
    /**
     * Used memory in GB. 'Total' - 'Available' (not free) memory,
     * with the (reclaimable) ZFS ARC cache subtracted out.
     */
    mem_used_gb: number;
    /** Total memory in GB */
    mem_total_gb: number;
    /**
     * [2.3.0+]
     * Reclaimable page cache + buffers in GB.
     */
    mem_buff_cache_gb?: number;
    /**
     * [2.3.0+]
     * ZFS ARC cache in GB. 0 when ZFS is not present.
     */
    mem_zfs_arc_gb?: number;
    /**
     * [2.3.0+]
     * Total swap in GB.
     */
    swap_total_gb?: number;
    /**
     * [2.3.0+]
     * Used swap in GB.
     */
    swap_used_gb?: number;
    /** Breakdown of individual disks, ie their usages, sizes, and mount points */
    disks: SingleDiskUsage[];
    /** Network ingress usage in MB */
    network_ingress_bytes?: number;
    /** Network egress usage in MB */
    network_egress_bytes?: number;
    /** The rate the system stats are being polled from the system */
    polling_rate: Timelength;
    /** Unix timestamp in milliseconds when stats were last polled */
    refresh_ts: I64;
    /** Unix timestamp in milliseconds when disk list was last refreshed */
    refresh_list_ts: I64;
}
export type GetSystemStatsResponse = SystemStats;
export declare enum TagColor {
    LightSlate = "LightSlate",
    Slate = "Slate",
    DarkSlate = "DarkSlate",
    LightRed = "LightRed",
    Red = "Red",
    DarkRed = "DarkRed",
    LightOrange = "LightOrange",
    Orange = "Orange",
    DarkOrange = "DarkOrange",
    LightAmber = "LightAmber",
    Amber = "Amber",
    DarkAmber = "DarkAmber",
    LightYellow = "LightYellow",
    Yellow = "Yellow",
    DarkYellow = "DarkYellow",
    LightLime = "LightLime",
    Lime = "Lime",
    DarkLime = "DarkLime",
    LightGreen = "LightGreen",
    Green = "Green",
    DarkGreen = "DarkGreen",
    LightEmerald = "LightEmerald",
    Emerald = "Emerald",
    DarkEmerald = "DarkEmerald",
    LightTeal = "LightTeal",
    Teal = "Teal",
    DarkTeal = "DarkTeal",
    LightCyan = "LightCyan",
    Cyan = "Cyan",
    DarkCyan = "DarkCyan",
    LightSky = "LightSky",
    Sky = "Sky",
    DarkSky = "DarkSky",
    LightBlue = "LightBlue",
    Blue = "Blue",
    DarkBlue = "DarkBlue",
    LightIndigo = "LightIndigo",
    Indigo = "Indigo",
    DarkIndigo = "DarkIndigo",
    LightViolet = "LightViolet",
    Violet = "Violet",
    DarkViolet = "DarkViolet",
    LightPurple = "LightPurple",
    Purple = "Purple",
    DarkPurple = "DarkPurple",
    LightFuchsia = "LightFuchsia",
    Fuchsia = "Fuchsia",
    DarkFuchsia = "DarkFuchsia",
    LightPink = "LightPink",
    Pink = "Pink",
    DarkPink = "DarkPink",
    LightRose = "LightRose",
    Rose = "Rose",
    DarkRose = "DarkRose"
}
export interface Tag {
    /**
     * The Mongo ID of the tag.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of serialized Tag) }`
     */
    _id?: MongoId;
    name: string;
    owner?: string;
    /** Hex color code with alpha for UI display */
    color?: TagColor;
}
export type GetTagResponse = Tag;
export type GetUpdateResponse = Update;
/**
 * Permission users at the group level.
 *
 * All users that are part of a group inherit the group's permissions.
 * A user can be a part of multiple groups. A user's permission on a particular resource
 * will be resolved to be the maximum permission level between the user's own permissions and
 * any groups they are a part of.
 */
export interface UserGroup {
    /**
     * The Mongo ID of the UserGroup.
     * This field is de/serialized from/to JSON as
     * `{ "_id": { "$oid": "..." }, ...(rest of serialized User) }`
     */
    _id?: MongoId;
    /** A name for the user group */
    name: string;
    /** Whether all users will implicitly have the permissions in this group. */
    everyone?: boolean;
    /** User ids of group members */
    users?: string[];
    /** Give the user group elevated permissions on all resources of a certain type */
    all?: Record<ResourceTarget["type"], PermissionLevelAndSpecifics | PermissionLevel>;
    /** Unix time (ms) when user group last updated */
    updated_at?: I64;
}
export type GetUserGroupResponse = UserGroup;
export type JsonObject = any;
export type ListActionsResponse = ActionListItem[];
export type ListAlertersResponse = AlerterListItem[];
export declare enum ContainerStateStatusEnum {
    Running = "running",
    Created = "created",
    Restarting = "restarting",
    Stopping = "stopping",
    Removing = "removing",
    Paused = "paused",
    Exited = "exited",
    Dead = "dead",
    Empty = ""
}
export declare enum PortTypeEnum {
    EMPTY = "",
    TCP = "tcp",
    UDP = "udp",
    SCTP = "sctp"
}
/** An open port on a container */
export interface Port {
    /** Host IP address that the container's port is mapped to */
    ip?: string;
    /** Port on the container */
    private_port?: number;
    /** Port exposed on the host */
    public_port?: number;
    typ?: PortTypeEnum;
}
/**
 * CPU and memory used by a container, or summed over a pod, stack
 * or agent. Read from the container's cgroup v2 files.
 * A field is None when it could not be measured, never 0.
 */
export interface ContainerUsage {
    /**
     * CPU in cores (1.5 = one and a half cores), averaged over
     * the agent's last sampling window.
     */
    cpu_cores?: number;
    /**
     * Working set memory in bytes: `memory.current` less the
     * reclaimable `inactive_file` page cache.
     */
    mem_bytes?: number;
    /** The `memory.max` limit in bytes, if one is set. */
    mem_limit_bytes?: number;
}
/**
 * Container summary returned by container list apis.
 * Populated from `podman ps -a --format json`.
 */
export interface ContainerListItem {
    /** The Server which hosts the container. */
    server_id?: string;
    /** The name of the Server which hosts the container. */
    server_name?: string;
    /** The first name in Names */
    name: string;
    /** The ID of this container */
    id?: string;
    /** The name of the image used when creating this container */
    image?: string;
    /** The ID of the image that this container was created from */
    image_id?: string;
    /** When the container was created (unix seconds) */
    created?: I64;
    /** The state of this container (e.g. `exited`) */
    state: ContainerStateStatusEnum;
    /** Additional human-readable status of this container (e.g. `Exited (0) 2 hours ago`) */
    status?: string;
    /**
     * The systemd unit which manages this container,
     * from the `PODMAN_SYSTEMD_UNIT` label quadlet sets. Eg `web.service`.
     */
    unit?: string;
    /** The pod the container belongs to, if any. */
    pod?: string;
    /** The network names attached to container */
    networks?: string[];
    /** Port mappings for the container */
    ports?: Port[];
    /** The volume / mount sources attached to container */
    volumes?: string[];
    /**
     * CPU and memory, for a running container on an agent with
     * stats monitoring on.
     */
    usage?: ContainerUsage;
}
export type ListAllContainersResponse = ContainerListItem[];
export declare enum StackServiceState {
    /** A one-shot service is inactive, with no failed result or stopped timer. */
    Idle = "Idle",
    Healthy = "Healthy",
    Unhealthy = "Unhealthy",
    Down = "Down",
    Running = "Running",
    Created = "Created",
    Paused = "Paused",
    Restarting = "Restarting",
    Exited = "Exited",
    Stopping = "Stopping",
    Removing = "Removing",
    Dead = "Dead",
    Unknown = "Unknown"
}
/** Selected systemd properties, without command lines or environment values. */
export interface SystemdUnitStatus {
    unit: string;
    load_state: string;
    active_state: string;
    sub_state: string;
    result: string;
}
export interface SystemdServiceStatus {
    service: SystemdUnitStatus;
    /** Installed or loaded timers that trigger this service. */
    timers: SystemdUnitStatus[];
    /**
     * systemd did not report on every timer, so one that triggers this
     * service may be missing from `timers`.
     */
    timers_incomplete?: boolean;
}
export interface StackService {
    stack_id: string;
    stack_name?: string;
    /** The unit file name, eg `web.container` */
    service: string;
    /** The unit */
    unit: QuadletUnit;
    /** The container backing the unit, if found. */
    container?: ContainerListItem;
    state: StackServiceState;
    /**
     * Systemd status for a unit that runs and exits. Absent on older agents
     * or when systemd could not be queried.
     */
    systemd?: SystemdServiceStatus;
    /** The container's usage, or for a pod, its members' summed. */
    usage?: ContainerUsage;
}
export type ListAllStackServicesResponse = StackService[];
/** An api key used to authenticate requests via request headers. */
export interface ApiKey {
    /** Unique key associated with secret */
    key: string;
    /** Hash of the secret */
    secret: string;
    /** User associated with the api key */
    user_id: string;
    /** Name associated with the api key for management */
    name: string;
    /** Timestamp of key creation */
    created_at: I64;
    /** Expiry of key, or 0 if never expires */
    expires: I64;
    /**
     * The addresses (ip or cidr) the key may be used from.
     * Any address if empty.
     */
    cidr_whitelist?: string[];
}
export type ListApiKeysForServiceUserResponse = ApiKey[];
export type ListApiKeysResponse = ApiKey[];
export type ListContainersResponse = ContainerListItem[];
export type ListFullActionsResponse = Action[];
export type ListFullAlertersResponse = Alerter[];
export type ListFullProceduresResponse = Procedure[];
export type ListFullReposResponse = Repo[];
export type ListFullResourceSyncsResponse = ResourceSync[];
export type ListFullServersResponse = Server[];
export type ListFullStacksResponse = Stack[];
export type ListGitProviderAccountsResponse = GitProviderAccount[];
export interface ProviderAccount {
    /** The account username. Required. */
    username: string;
    /** The account access token. Required. */
    token?: string;
}
export interface GitProvider {
    /** The git provider domain. Default: `github.com`. */
    domain: string;
    /** Whether to use https. Default: true. */
    https: boolean;
    /** The accounts on the git provider. Required. */
    accounts: ProviderAccount[];
}
export type ListGitProvidersFromConfigResponse = GitProvider[];
export interface ImageRegistry {
    /** The image provider domain. Default: `docker.io`. */
    domain: string;
    /** The accounts on the registry. Required. */
    accounts: ProviderAccount[];
    /**
     * Available organizations on the registry provider.
     * Used to push an image under an organization's repo rather than an account's repo.
     */
    organizations?: string[];
}
export type ListImageRegistriesFromConfigResponse = ImageRegistry[];
export type ListImageRegistryAccountsResponse = ImageRegistryAccount[];
export type ListOnboardingKeysResponse = OnboardingKey[];
export type UserTarget = 
/** User Id */
{
    type: "User";
    id: string;
}
/** UserGroup Id */
 | {
    type: "UserGroup";
    id: string;
};
/** Representation of a User or UserGroups permission on a resource. */
export interface Permission {
    /** The id of the permission document */
    _id?: MongoId;
    /** The target User / UserGroup */
    user_target: UserTarget;
    /** The target resource */
    resource_target: ResourceTarget;
    /** The permission level for the [user_target] on the [resource_target]. */
    level?: PermissionLevel;
    /** Any specific permissions for the [user_target] on the [resource_target]. */
    specific?: Array<SpecificPermission>;
}
export type ListPermissionsResponse = Permission[];
export declare enum ProcedureState {
    /** Currently running */
    Running = "Running",
    /** Last run successful */
    Ok = "Ok",
    /** Last run failed */
    Failed = "Failed",
    /** Other case (never run) */
    Unknown = "Unknown"
}
export interface ProcedureListItemInfo {
    /** Number of stages procedure has. */
    stages: I64;
    /** Reflect whether last run successful / currently running. */
    state: ProcedureState;
    /** Procedure last successful run timestamp in ms. */
    last_run_at?: I64;
    /**
     * If the procedure has schedule enabled, this is the
     * next scheduled run time in unix ms.
     */
    next_scheduled_run?: I64;
    /**
     * If there is an error parsing schedule expression,
     * it will be given here.
     */
    schedule_error?: string;
}
export type ProcedureListItem = ResourceListItem<ProcedureListItemInfo>;
export type ListProceduresResponse = ProcedureListItem[];
export declare enum RepoState {
    /** Currently cloning */
    Cloning = "Cloning",
    /** Currently pulling */
    Pulling = "Pulling",
    /** Last clone / pull successful (or never cloned) */
    Ok = "Ok",
    /** Last clone / pull failed */
    Failed = "Failed",
    /** Unknown case */
    Unknown = "Unknown"
}
export interface RepoListItemInfo {
    /** The server that repo sits on. */
    server_id: string;
    /** The name of the server that repo sits on. */
    server_name?: string;
    /** Repo last cloned / pulled timestamp in ms. */
    last_pulled_at: I64;
    /** The git provider domain */
    git_provider: string;
    /** The configured repo */
    repo: string;
    /** The configured branch */
    branch: string;
    /** Full link to the repo. */
    repo_link: string;
    /** The repo state */
    state: RepoState;
    /** If the repo is cloned, will be the cloned short commit hash. */
    cloned_hash?: string;
    /** If the repo is cloned, will be the cloned commit message. */
    cloned_message?: string;
    /** Will be the latest remote short commit hash. */
    latest_hash?: string;
}
export type RepoListItem = ResourceListItem<RepoListItemInfo>;
export type ListReposResponse = RepoListItem[];
export declare enum ResourceSyncState {
    /** Currently syncing */
    Syncing = "Syncing",
    /** Updates pending */
    Pending = "Pending",
    /** Last sync successful (or never synced). No Changes pending */
    Ok = "Ok",
    /** Last sync failed */
    Failed = "Failed",
    /** Other case */
    Unknown = "Unknown"
}
export interface ResourceSyncListItemInfo {
    /** Unix timestamp of last sync, or 0 */
    last_sync_ts: I64;
    /** Whether sync is `files_on_host` mode. */
    files_on_host: boolean;
    /** Whether sync has file contents defined. */
    file_contents: boolean;
    /** Whether sync has `managed` mode enabled. */
    managed: boolean;
    /** Resource paths to the files. */
    resource_path: string[];
    /** Linked repo, if one is attached. */
    linked_repo: string;
    /** The name of the linked repo, if one is attached. */
    linked_repo_name?: string;
    /** The git provider domain. */
    git_provider: string;
    /** The Github repo used as the source of the sync resources */
    repo: string;
    /** The branch of the repo */
    branch: string;
    /** Full link to the repo. */
    repo_link: string;
    /** Short commit hash of last sync, or empty string */
    last_sync_hash?: string;
    /** Commit message of last sync, or empty string */
    last_sync_message?: string;
    /** State of the sync. Reflects whether most recent sync successful. */
    state: ResourceSyncState;
}
export type ResourceSyncListItem = ResourceListItem<ResourceSyncListItemInfo>;
export type ListResourceSyncsResponse = ResourceSyncListItem[];
/** A scheduled Action / Procedure run. */
export interface Schedule {
    /** Procedure or Alerter */
    target: ResourceTarget;
    /** Readable name of the target resource */
    name: string;
    /** The format of the schedule expression */
    schedule_format: ScheduleFormat;
    /** The schedule for the run */
    schedule: string;
    /** Whether the scheduled run is enabled */
    enabled: boolean;
    /** Custom schedule timezone if it exists */
    schedule_timezone: string;
    /** Last run timestamp in ms. */
    last_run_at?: I64;
    /** Next scheduled run time in unix ms. */
    next_scheduled_run?: I64;
    /**
     * If there is an error parsing schedule expression,
     * it will be given here.
     */
    schedule_error?: string;
    /** Resource tags. */
    tags: string[];
}
export type ListSchedulesResponse = Schedule[];
export declare enum ServerState {
    /** Server health check passing. */
    Ok = "Ok",
    /** Server is unreachable. */
    NotOk = "NotOk",
    /** Server is disabled. */
    Disabled = "Disabled"
}
export interface __Serror {
    error: string;
    trace: string[];
}
export type _Serror = __Serror;
/** Realtime minimal system stats data (zero allocation) */
export interface MinimalSystemStats {
    /** Cpu usage percentage */
    cpu_perc: number;
    /** Load average (1m, 5m, 15m) */
    load_average: SystemLoadAverage;
    /**
     * This is really the 'Free' memory, not the 'Available' memory.
     * It may be different than mem_total_gb - mem_used_gb.
     */
    mem_free_gb: number;
    /**
     * Used memory in GB. 'Total' - 'Available' (not free) memory,
     * with the (reclaimable) ZFS ARC cache subtracted out.
     */
    mem_used_gb: number;
    /** Total memory in GB */
    mem_total_gb: number;
    /** Reclaimable page cache + buffers in GB. */
    mem_buff_cache_gb: number;
    /** ZFS ARC cache in GB. 0 when ZFS is not present. */
    mem_zfs_arc_gb: number;
    /** Total swap in GB. */
    swap_total_gb: number;
    /** Used swap in GB. */
    swap_used_gb: number;
    /** Total size of all disks combined in GB */
    disk_total_gb: number;
    /** Used portion of all disks combined in GB */
    disk_used_gb: number;
    /** Network ingress usage in MB */
    network_ingress_bytes: number;
    /** Network egress usage in MB */
    network_egress_bytes: number;
    /** The rate the system stats are being polled from the system */
    polling_rate: Timelength;
    /** Unix timestamp in milliseconds when stats were last polled */
    refresh_ts: I64;
    /** Unix timestamp in milliseconds when disk list was last refreshed */
    refresh_list_ts: I64;
}
/** Just the server alerting thresholds */
export interface ServerAlertingThresholds {
    /** The percentage threshhold which triggers WARNING state for CPU. */
    cpu_warning: number;
    /** The percentage threshhold which triggers CRITICAL state for CPU. */
    cpu_critical: number;
    /** The percentage threshhold which triggers WARNING state for MEM. */
    mem_warning: number;
    /** The percentage threshhold which triggers CRITICAL state for MEM. */
    mem_critical: number;
    /** The percentage threshhold which triggers WARNING state for DISK. */
    disk_warning: number;
    /** The percentage threshhold which triggers CRITICAL state for DISK. */
    disk_critical: number;
}
export interface ServerListItemInfo {
    /** The server's state. */
    state: ServerState;
    /**
     * If there is an error reaching
     * the server, message will be given here.
     */
    err?: _Serror;
    /** System stats, if available */
    stats?: MinimalSystemStats;
    /**
     * CPU and memory summed over this agent's running containers.
     * For a rootless agent, that user's usage.
     */
    usage?: ContainerUsage;
    /** The server alerting thresholds */
    alerting_thresholds: ServerAlertingThresholds;
    /** The server's number of physical cores. */
    core_count?: number;
    /** The server's number of logical cores. */
    logical_core_count?: number;
    /** Region of the server. */
    region: string;
    /**
     * External address of the server (reachable by users).
     * Used with links.
     */
    external_address?: string;
    /** Host public ip, if it could be resolved. */
    public_ip?: string;
    /** Whether server is configured to send disconnected alerts. */
    send_unreachable_alerts: boolean;
    /** Whether server is configured to send cpu alerts. */
    send_cpu_alerts: boolean;
    /** Whether server is configured to send mem alerts. */
    send_mem_alerts: boolean;
    /** Whether server is configured to send disk alerts. */
    send_disk_alerts: boolean;
    /** Whether server is configured to send version mismatch alerts. */
    send_version_mismatch_alerts: boolean;
    /** The Komodo Periphery version. */
    version?: string;
    /** The public key of Periphery */
    public_key?: string;
    /**
     * The user a rootless agent runs as. None for an agent running as
     * root, or one that never connected. Kept from the last connection
     * while the agent is disconnected.
     */
    rootless_user?: string;
    /**
     * The hostname of the machine the agent runs on. Agents on one
     * machine share it, so the UI groups them by it. Kept from the
     * last connection while the agent is disconnected.
     */
    host_name?: string;
    /**
     * If a Periphery fails to authenticate to Core with invalid Periphery public key,
     * it will be stored here to accept the connection later on.
     */
    attempted_public_key?: string;
}
export type ServerListItem = ResourceListItem<ServerListItemInfo>;
export type ListServersResponse = ServerListItem[];
/** The image a stack's `.build` unit makes, as its Server has it. */
export interface StackBuildImage {
    /** The unit file, eg `app.build` */
    file: string;
    /** The image tag it makes: its `ImageTag=`, else `localhost/<name>`. */
    image: string;
    /** The image ID, if the Server has the image. */
    id?: string;
    /** When the image was built, unix ms. */
    created?: I64;
}
export type ListStackBuildImagesResponse = StackBuildImage[];
export type ListStackServicesResponse = StackService[];
export declare enum StackState {
    /** The stack is currently re/deploying */
    Deploying = "deploying",
    /** All containers are running. */
    Running = "running",
    /** All containers are paused */
    Paused = "paused",
    /** All contianers are stopped */
    Stopped = "stopped",
    /** All containers are created */
    Created = "created",
    /** All containers are restarting */
    Restarting = "restarting",
    /** All containers are dead */
    Dead = "dead",
    /** All containers are removing */
    Removing = "removing",
    /** The containers are in a mix of states */
    Unhealthy = "unhealthy",
    /** The stack is not deployed */
    Down = "down",
    /** Server not reachable for status */
    Unknown = "unknown"
}
export interface StackListItemInfo {
    /** The server that stack is deployed on. */
    server_id: string;
    /** The name of the server that stack is deployed on. */
    server_name?: string;
    /** Linked repo, if one is attached. */
    linked_repo: string;
    /** The name of the linked repo, if one is attached. */
    linked_repo_name?: string;
    /** The git provider domain */
    git_provider: string;
    /** The configured repo */
    repo: string;
    /** The configured branch */
    branch: string;
    /** Full link to the repo. */
    repo_link: string;
    /** The stack state */
    state: StackState;
    /** A string conveying the status of the stack. */
    status?: string;
    /**
     * The quadlet units that are part of the stack.
     * If deployed, will be `deployed_units`.
     * Otherwise, its `latest_units`
     */
    units: QuadletUnit[];
    /**
     * If the stack directory has no quadlet units, or could not be read.
     * If true, this is an unhealthy state, and deploying will fail.
     */
    missing_units: boolean;
    /** Deployed short commit hash, or null. */
    deployed_hash?: string;
    /** Latest short commit hash, or null. */
    latest_hash?: string;
    /**
     * Set while the latest files wait for a signature, on a Server that
     * only takes signed deploys. It is what `quomodo-sign` takes to sign
     * them.
     */
    awaiting_signature?: string;
    /**
     * CPU and memory summed over the stack's running containers,
     * including pod members.
     */
    usage?: ContainerUsage;
}
export type StackListItem = ResourceListItem<StackListItemInfo>;
export type ListStacksResponse = StackListItem[];
/** Information about a process on the system. */
export interface SystemProcess {
    /** The process PID */
    pid: number;
    /** The process name */
    name: string;
    /** The path to the process executable */
    exe?: string;
    /** The command used to start the process */
    cmd: string[];
    /** The time the process was started */
    start_time?: number;
    /**
     * The cpu usage percentage of the process.
     * This is in core-percentage, eg 100% is 1 full core, and
     * an 8 core machine would max at 800%.
     */
    cpu_perc: number;
    /** The memory usage of the process in MB */
    mem_mb: number;
    /** Process disk read in KB/s */
    disk_read_kb: number;
    /** Process disk write in KB/s */
    disk_write_kb: number;
}
export type ListSystemProcessesResponse = SystemProcess[];
export type ListTagsResponse = Tag[];
export type ListUserGroupsResponse = UserGroup[];
export type ListUserTargetPermissionsResponse = Permission[];
export type ListUsersResponse = User[];
export type MongoDocument = any;
export interface ProcedureQuerySpecifics {
    /**
     * Query only for Procedures matching these states.
     * If empty, does not filter by state.
     */
    states?: ProcedureState[];
    /**
     * Query only for Procedures with (or without)
     * a schedule configured.
     */
    scheduled?: boolean;
}
export type ProcedureQuery = ResourceQuery<ProcedureQuerySpecifics>;
export type PushRecentlyViewedResponse = NoData;
export interface RepoQuerySpecifics {
    /** Filter repos by their repo. */
    repos?: string[];
    /**
     * Query only for Repos on these Servers.
     * If empty, does not filter by Server.
     * Only accepts Server id (not name).
     */
    server_ids?: string[];
    /**
     * Query only for Repos matching these states.
     * If empty, does not filter by state.
     */
    states?: RepoState[];
}
export type RepoQuery = ResourceQuery<RepoQuerySpecifics>;
export interface ResourceSyncQuerySpecifics {
    /** Filter syncs by their repo. */
    repos?: string[];
    /**
     * Query only for Builds with these linked repos.
     * Only accepts Repo id (not name).
     */
    linked_repos?: string[];
}
export type ResourceSyncQuery = ResourceQuery<ResourceSyncQuerySpecifics>;
export type SearchContainerLogResponse = Log;
export type SearchStackLogResponse = Log;
export interface ServerQuerySpecifics {
    /**
     * Query only for Servers matching these states.
     * If empty, does not filter by state.
     */
    states?: ServerState[];
}
/** Server-specific query */
export type ServerQuery = ResourceQuery<ServerQuerySpecifics>;
export type SetLastSeenUpdateResponse = NoData;
export interface StackQuerySpecifics {
    server_ids?: string[];
    linked_repos?: string[];
    repos?: string[];
    states?: StackState[];
}
export type StackQuery = ResourceQuery<StackQuerySpecifics>;
export type U64 = number;
export type UpdateGitProviderAccountResponse = GitProviderAccount;
export type UpdateImageRegistryAccountResponse = ImageRegistryAccount;
export type UpdateOnboardingKeyResponse = OnboardingKey;
export type UpdatePermissionOnResourceTypeResponse = NoData;
export type UpdatePermissionOnTargetResponse = NoData;
export type UpdateProcedureResponse = Procedure;
export type UpdateResourceMetaResponse = NoData;
export type UpdateServiceUserDescriptionResponse = User;
export type UpdateUserAdminResponse = NoData;
export type UpdateUserBasePermissionsResponse = NoData;
export type Usize = number;
export type _PartialActionConfig = Partial<ActionConfig>;
export type _PartialAlerterConfig = Partial<AlerterConfig>;
export type _PartialGitProviderAccount = Partial<GitProviderAccount>;
export type _PartialImageRegistryAccount = Partial<ImageRegistryAccount>;
export type _PartialProcedureConfig = Partial<ProcedureConfig>;
export type _PartialRepoConfig = Partial<RepoConfig>;
export type _PartialResourceSyncConfig = Partial<ResourceSyncConfig>;
export type _PartialServerConfig = Partial<ServerConfig>;
export type _PartialStackConfig = Partial<StackConfig>;
export type _PartialTag = Partial<Tag>;
/** **Admin only.** Add a user to a user group. Response: [UserGroup] */
export interface AddUserToUserGroup {
    /** The name or id of UserGroup that user should be added to. */
    user_group: string;
    /** The id or username of the user to add */
    user: string;
}
/**
 * **Admin only.** Backs up the Komodo Core database to compressed jsonl files.
 * Response: [Update]. Aliases: `backup-database`, `backup-db`, `backup`.
 *
 * Mount a folder to `/backups`, and Core will use it to create
 * timestamped database dumps, which can be restored using
 * the Komodo CLI.
 *
 * https://komo.do/docs/setup/backup
 */
export interface BackupCoreDatabase {
}
/** Clones multiple Repos in parallel that match pattern. Response: [BatchExecutionResponse]. */
export interface BatchCloneRepo {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* repos
     * foo-*
     * # add some more
     * extra-repo-1, extra-repo-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
}
/** Deploys multiple Stacks in parallel that match pattern. Response: [BatchExecutionResponse]. */
export interface BatchDeployStack {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* stacks
     * foo-*
     * # add some more
     * extra-stack-1, extra-stack-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
    /**
     * Rebuild every `.build` in scope without podman's layer cache, so
     * steps like `apk upgrade` run again. Containers using a rebuilt image
     * restart only if the image changed.
     */
    no_cache?: boolean;
}
/** Deploys multiple Stacks if changed in parallel that match pattern. Response: [BatchExecutionResponse]. */
export interface BatchDeployStackIfChanged {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* stacks
     * foo-*
     * # add some more
     * extra-stack-1, extra-stack-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
}
/** Destroys multiple Stacks in parallel that match pattern. Response: [BatchExecutionResponse]. */
export interface BatchDestroyStack {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* stacks
     * foo-*
     * # add some more
     * extra-stack-1, extra-stack-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
}
export interface BatchExecutionResponseItemErr {
    name: string;
    error: _Serror;
}
/** Pulls multiple Repos in parallel that match pattern. Response: [BatchExecutionResponse]. */
export interface BatchPullRepo {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* repos
     * foo-*
     * # add some more
     * extra-repo-1, extra-repo-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
}
/** Pulls multiple Stacks in parallel that match pattern. Response: [BatchExecutionResponse]. */
export interface BatchPullStack {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* stacks
     * foo-*
     * # add some more
     * extra-stack-1, extra-stack-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
}
/** Runs multiple Actions in parallel that match pattern. Response: [BatchExecutionResponse] */
export interface BatchRunAction {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* actions
     * foo-*
     * # add some more
     * extra-action-1, extra-action-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
}
/** Runs multiple Procedures in parallel that match pattern. Response: [BatchExecutionResponse]. */
export interface BatchRunProcedure {
    /**
     * Id or name or wildcard pattern or regex.
     * Supports multiline and comma delineated combinations of the above.
     *
     * Example:
     * ```text
     * # match all foo-* procedures
     * foo-*
     * # add some more
     * extra-procedure-1, extra-procedure-2
     * ```
     */
    pattern: string;
    /**
     * Filter matches by tag.
     * If empty, skips tag filtering.
     */
    tags?: string[];
}
/** Cancels the target action run. Response: [Update] */
export interface CancelAction {
    /** Id or name */
    action: string;
    /**
     * The update id associated with the specific
     * run to cancel
     * Must provide either `action`
     * or `update_id`
     */
    update_id?: string;
}
/** Cancels the target procedure run. Response: [Update] */
export interface CancelProcedure {
    /** Id or name */
    procedure: string;
    /**
     * The update id associated with the specific
     * run to cancel
     * Must provide either `action`
     * or `update_id`
     */
    update_id?: string;
}
/**
 * **Admin only.** Clears all repos from the Core repo cache.
 * Response: [Update]
 */
export interface ClearRepoCache {
}
/**
 * Clones the target repo. Response: [Update].
 *
 * Note. Repo must have server attached at `server_id`.
 *
 * 1. Clones the repo on the target server using `git clone https://{$token?}@github.com/${repo} -b ${branch}`.
 * The token will only be used if a github account is specified,
 * and must be declared in the periphery configuration on the target server.
 * 2. If `on_clone` and `on_pull` are specified, they will be executed.
 * `on_clone` will be executed before `on_pull`.
 */
export interface CloneRepo {
    /** Id or name */
    repo: string;
}
/**
 * **Admin only.** Close the Alert at the given id.
 * Response: [NoData]
 */
export interface CloseAlert {
    /** The id of the Alert to close. */
    id: string;
}
/**
 * Exports matching resources, and writes to the target sync's resource file. Response: [Update]
 *
 * Note. Will fail if the Sync is not `managed`.
 */
export interface CommitSync {
    /** Id or name */
    sync: string;
}
/**
 * Creates a new action with given `name` and the configuration
 * of the action at the given `id`. Response: [Action].
 */
export interface CopyAction {
    /** The name of the new action. */
    name: string;
    /** The id of the action to copy. */
    id: string;
}
/**
 * Creates a new alerter with given `name` and the configuration
 * of the alerter at the given `id`. Response: [Alerter].
 */
export interface CopyAlerter {
    /** The name of the new alerter. */
    name: string;
    /** The id of the alerter to copy. */
    id: string;
}
/**
 * Creates a new procedure with given `name` and the configuration
 * of the procedure at the given `id`. Response: [Procedure].
 */
export interface CopyProcedure {
    /** The name of the new procedure. */
    name: string;
    /** The id of the procedure to copy. */
    id: string;
}
/**
 * Creates a new repo with given `name` and the configuration
 * of the repo at the given `id`. Response: [Repo].
 */
export interface CopyRepo {
    /** The name of the new repo. */
    name: string;
    /** The id of the repo to copy. */
    id: string;
}
/**
 * Creates a new sync with given `name` and the configuration
 * of the sync at the given `id`. Response: [ResourceSync].
 */
export interface CopyResourceSync {
    /** The name of the new sync. */
    name: string;
    /** The id of the sync to copy. */
    id: string;
}
/**
 * Creates a new server with given `name` and the configuration
 * of the server at the given `id`. Response: [Server].
 */
export interface CopyServer {
    /** The name of the new server. */
    name: string;
    /** The id of the server to copy. */
    id: string;
    /** Initial public key to assign to Server. */
    public_key?: string;
}
/**
 * Creates a new stack with given `name` and the configuration
 * of the stack at the given `id`. Response: [Stack].
 */
export interface CopyStack {
    /** The name of the new stack. */
    name: string;
    /** The id of the stack to copy. */
    id: string;
}
/** Create an action. Response: [Action]. */
export interface CreateAction {
    /** The name given to newly created action. */
    name: string;
    /** Optional partial config to initialize the action with. */
    config?: _PartialActionConfig;
}
/** Create an alerter. Response: [Alerter]. */
export interface CreateAlerter {
    /** The name given to newly created alerter. */
    name: string;
    /** Optional partial config to initialize the alerter with. */
    config?: _PartialAlerterConfig;
}
/**
 * **Admin only**. Create an api key for a service user.
 * Response: [CreateApiKeyResponse].
 */
export interface CreateApiKeyForServiceUser {
    /** Must be service user */
    user_id: string;
    /** The name for the api key */
    name: string;
    /**
     * A unix timestamp in millseconds specifying api key expire time.
     * Default is 0, which means no expiry.
     */
    expires?: I64;
}
/**
 * **Admin only.** Create a git provider account.
 * Response: [GitProviderAccount].
 */
export interface CreateGitProviderAccount {
    /**
     * The initial account config. Anything in the _id field will be ignored,
     * as this is generated on creation.
     */
    account: _PartialGitProviderAccount;
}
/**
 * **Admin only.** Create an image registry account.
 * Response: [ImageRegistryAccount].
 *
 * Pre v2.3.0, called `CreateDockerRegistryAccount`
 */
export interface CreateImageRegistryAccount {
    account: _PartialImageRegistryAccount;
}
/**
 * **Admin only.** Create a local user.
 * Response: [User].
 *
 * Note. Not to be confused with /auth/SignUpLocalUser.
 * This method requires admin user credentials, and can
 * bypass disabled user registration.
 */
export interface CreateLocalUser {
    /** The username for the local user. */
    username: string;
    /** A password for the local user. */
    password: string;
}
/**
 * **Admin only.** Create a Server onboarding key.
 * Response: [CreateOnboardingKeyResponse].
 *
 * Note. The 'periphery_public_key' on default Server config will
 * be overridden with the actual public key once its generated by Periphery
 * as part of the onboarding flow.
 */
export interface CreateOnboardingKey {
    /** The name for the creation key */
    name: string;
    /**
     * A unix timestamp in millseconds specifying api key expire time.
     * Default is 0, which means no expiry.
     */
    expires?: I64;
    /**
     * Optionally specify an existing private key, otherwise
     * generate fresh key. This key is not stored directly,
     * only the public key.
     */
    private_key?: string;
    /** Default tags to apply to Servers created using this key. */
    tags?: string[];
    /**
     * Allows the Onboarding Key to be used to:
     *
     * 1. Enable a disabled Server
     * 2. Update existing Server's public keys.
     */
    privileged?: boolean;
    /** Optional. New Servers copy this Server's config. */
    copy_server?: string;
}
/** The response for [CreateOnboardingKey] */
export interface CreateOnboardingKeyResponse {
    /** pkcs8 encoded private key */
    private_key: string;
    /** The created ServerOnboardingKey */
    created: OnboardingKey;
}
/** Create a procedure. Response: [Procedure]. */
export interface CreateProcedure {
    /** The name given to newly created build. */
    name: string;
    /** Optional partial config to initialize the procedure with. */
    config?: _PartialProcedureConfig;
}
/** Create a repo. Response: [Repo]. */
export interface CreateRepo {
    /** The name given to newly created repo. */
    name: string;
    /** Optional partial config to initialize the repo with. */
    config?: _PartialRepoConfig;
}
/** Create a sync. Response: [ResourceSync]. */
export interface CreateResourceSync {
    /** The name given to newly created sync. */
    name: string;
    /** Optional partial config to initialize the sync with. */
    config?: _PartialResourceSyncConfig;
}
/** Create a server. Response: [Server]. */
export interface CreateServer {
    /** The name given to newly created server. */
    name: string;
    /** Optional partial config to initialize the server with. */
    config?: _PartialServerConfig;
    /** Initial public key to assign to Server. */
    public_key?: string;
}
/**
 * **Admin only.** Create a service user.
 * Response: [User].
 */
export interface CreateServiceUser {
    /** The username for the service user. */
    username: string;
    /** A description for the service user. */
    description: string;
}
/** Create a stack. Response: [Stack]. */
export interface CreateStack {
    /** The name given to newly created stack. */
    name: string;
    /** Optional partial config to initialize the stack with. */
    config?: _PartialStackConfig;
}
/** Create a tag. Response: [Tag]. */
export interface CreateTag {
    /** The name of the tag. */
    name: string;
    /** Tag color. Default: Slate. */
    color?: TagColor;
}
/** **Admin only.** Create a user group. Response: [UserGroup] */
export interface CreateUserGroup {
    /** The name to assign to the new UserGroup */
    name: string;
}
/** Configuration for a Custom alerter endpoint. */
export interface CustomAlerterEndpoint {
    /** The http/s endpoint to send the POST to */
    url: string;
}
/**
 * Deletes the action at the given id, and returns the deleted action.
 * Response: [Action]
 */
export interface DeleteAction {
    /** The id or name of the action to delete. */
    id: string;
}
/**
 * Deletes the alerter at the given id, and returns the deleted alerter.
 * Response: [Alerter]
 */
export interface DeleteAlerter {
    /** The id or name of the alerter to delete. */
    id: string;
}
/**
 * **Admin only.** Delete an api key for a service user.
 * Response: [NoData].
 */
export interface DeleteApiKeyForServiceUser {
    key: string;
}
/**
 * **Admin only.** Delete a git provider account.
 * Response: [DeleteGitProviderAccountResponse].
 */
export interface DeleteGitProviderAccount {
    /** The id of the git provider to delete */
    id: string;
}
/**
 * **Admin only.** Delete an image registry account.
 * Response: [ImageRegistryAccount].
 *
 * Pre v2.3.0, called `DeleteDockerRegistryAccount`
 */
export interface DeleteImageRegistryAccount {
    /** The id of the image registry account to delete */
    id: string;
}
/**
 * **Admin only.** Delete an onboarding key.
 * Response: The deleted [OnboardingKey].
 */
export interface DeleteOnboardingKey {
    public_key: string;
}
/**
 * Deletes the procedure at the given id, and returns the deleted procedure.
 * Response: [Procedure]
 */
export interface DeleteProcedure {
    /** The id or name of the procedure to delete. */
    id: string;
}
/**
 * Deletes the repo at the given id, and returns the deleted repo.
 * Response: [Repo]
 */
export interface DeleteRepo {
    /** The id or name of the repo to delete. */
    id: string;
}
/**
 * Deletes the sync at the given id, and returns the deleted sync.
 * Response: [ResourceSync]
 */
export interface DeleteResourceSync {
    /** The id or name of the sync to delete. */
    id: string;
}
/**
 * Deletes the server at the given id, and returns the deleted server.
 * Response: [Server]
 */
export interface DeleteServer {
    /** The id or name of the server to delete. */
    id: string;
}
/**
 * Deletes the stack at the given id, and returns the deleted stack.
 * Response: [Stack]
 */
export interface DeleteStack {
    /** The id or name of the stack to delete. */
    id: string;
}
/**
 * Delete a tag, and return the deleted tag. Response: [Tag].
 *
 * Note. Will also remove this tag from all attached resources.
 */
export interface DeleteTag {
    /** The id of the tag to delete. */
    id: string;
}
/**
 * **Admin only**. Delete a user.
 * Admins can delete any non-admin user.
 * Only Super Admin can delete an admin.
 * No users can delete a Super Admin user.
 * User cannot delete themselves.
 * Response: [NoData].
 */
export interface DeleteUser {
    /** User id or username */
    user: string;
}
/** **Admin only.** Delete a user group. Response: [UserGroup] */
export interface DeleteUserGroup {
    /** The id of the UserGroup */
    id: string;
}
/** Deploys the target stack. `docker compose up`. Response: [Update] */
export interface DeployStack {
    /** Id or name */
    stack: string;
    /**
     * Filter to only deploy specific services.
     * If empty, will deploy all services.
     *
     * Note. For Swarm mode Stacks, this field is not supported and will be ignored.
     */
    services?: string[];
    /**
     * Rebuild every `.build` in scope without podman's layer cache, so
     * steps like `apk upgrade` run again. Containers using a rebuilt image
     * restart only if the image changed.
     */
    no_cache?: boolean;
}
/**
 * Checks deployed contents vs latest contents,
 * and only if any changes found
 * will `docker compose up`. Response: [Update]
 */
export interface DeployStackIfChanged {
    /** Id or name */
    stack: string;
}
/** Destoys the target stack. `docker compose down`. Response: [Update] */
export interface DestroyStack {
    /** Id or name */
    stack: string;
}
/** Configuration for a Discord alerter. */
export interface DiscordAlerterEndpoint {
    /** The Discord webhook url */
    url: string;
}
export interface EnvironmentVar {
    variable: string;
    value: string;
}
export interface ResourceToml<PartialConfig> {
    /** The resource name. Required */
    name: string;
    /** The resource description. Optional. */
    description?: string;
    /** Mark resource as a template */
    template?: boolean;
    /** Tag ids or names. Optional */
    tags?: string[];
    /**
     * Optional. Only relevant for deployments / stacks.
     *
     * Will ensure deployment / stack is running with the latest configuration.
     * Deploy actions to achieve this will be included in the sync.
     * Default is false.
     */
    deploy?: boolean;
    /**
     * Optional. Only relevant for deployments / stacks using the 'deploy' sync feature.
     *
     * Specify other deployments / stacks by name as dependencies.
     * The sync will ensure the deployment / stack will only be deployed 'after' its dependencies.
     */
    after?: string[];
    /** Resource specific configuration. */
    config?: PartialConfig;
}
export interface PermissionToml {
    /**
     * Id can be:
     * - resource name. `id = "abcd-build"`
     * - regex matching resource names. `id = "\^(.+)-build-([0-9]+)$\"`
     */
    target: ResourceTarget;
    /**
     * The permission level:
     * - None
     * - Read
     * - Execute
     * - Write
     */
    level?: PermissionLevel;
    /** Any [SpecificPermissions](SpecificPermission) on the resource */
    specific?: Array<SpecificPermission>;
}
export interface UserGroupToml {
    /** User group name */
    name: string;
    /** Whether all users will implicitly have the permissions in this group. */
    everyone?: boolean;
    /** Users in the group */
    users?: string[];
    /** Give the user group elevated permissions on all resources of a certain type */
    all?: Record<ResourceTarget["type"], PermissionLevelAndSpecifics | PermissionLevel>;
    /** Permissions given to the group */
    permissions?: PermissionToml[];
}
/** Specifies resources to sync on Komodo */
export interface ResourcesToml {
    /** Declare a server */
    servers?: ResourceToml<_PartialServerConfig>[];
    /** Declare a stack */
    stacks?: ResourceToml<_PartialStackConfig>[];
    /**
     * Declare a build
     * Declare a repo
     */
    repos?: ResourceToml<_PartialRepoConfig>[];
    /** Declare a procedure */
    procedures?: ResourceToml<_PartialProcedureConfig>[];
    /** Declare an action */
    actions?: ResourceToml<_PartialActionConfig>[];
    /** Declare an alerter */
    alerters?: ResourceToml<_PartialAlerterConfig>[];
    /** Declare a resource sync */
    resource_syncs?: ResourceToml<_PartialResourceSyncConfig>[];
    /** Declare a user group */
    user_groups?: UserGroupToml[];
}
/**
 * Get sync toml for all resources which the user has permissions to view.
 * Response: [TomlResponse].
 */
export interface ExportAllResourcesToToml {
    /**
     * Whether to include any resources (servers, stacks, etc.)
     * in the exported contents.
     * Default: `true`
     */
    include_resources: boolean;
    /**
     * Filter resources by tag.
     * Accepts tag name or id. Empty array will not filter by tag.
     */
    tags?: string[];
    /**
     * Whether to include user groups in the exported contents.
     * Default: false
     */
    include_user_groups?: boolean;
    /**
     * Pass an existing [ResourcesToml] to preserve
     * the meta configuration.
     */
    existing?: ResourcesToml;
}
/**
 * Get sync toml for specific resources, variables, and user groups.
 * Response: [TomlResponse].
 */
export interface ExportResourcesToToml {
    /** The targets to include in the export. */
    targets?: ResourceTarget[];
    /** The user group names or ids to include in the export. */
    user_groups?: string[];
    /**
     * Pass an existing [ResourcesToml] to preserve
     * the meta configuration.
     */
    existing?: ResourcesToml;
}
/**
 * **Admin only.**
 * Find a user.
 * Response: [FindUserResponse]
 */
export interface FindUser {
    /** Id or username */
    user: string;
}
/** Get a specific action. Response: [Action]. */
export interface GetAction {
    /** Id or name */
    action: string;
}
/** Get current action state for the action. Response: [ActionActionState]. */
export interface GetActionActionState {
    /** Id or name */
    action: string;
}
/**
 * Gets a summary of data relating to all actions.
 * Response: [GetActionsSummaryResponse].
 */
export interface GetActionsSummary {
}
/** Response for [GetActionsSummary]. */
export interface GetActionsSummaryResponse {
    /** The total number of actions. */
    total: number;
    /** The number of actions with Ok state. */
    ok: number;
    /** The number of actions currently running. */
    running: number;
    /** The number of actions with failed state. */
    failed: number;
    /** The number of actions with unknown state. */
    unknown: number;
}
/** Get an alert: Response: [Alert]. */
export interface GetAlert {
    id: string;
}
/** Get a specific alerter. Response: [Alerter]. */
export interface GetAlerter {
    /** Id or name */
    alerter: string;
}
/**
 * Gets a summary of data relating to all alerters.
 * Response: [GetAlertersSummaryResponse].
 */
export interface GetAlertersSummary {
}
/** Response for [GetAlertersSummary]. */
export interface GetAlertersSummaryResponse {
    total: number;
}
/**
 * Get the container log's tail, split by stdout/stderr.
 * Response: [Log].
 *
 * Note. This call will hit the underlying server directly for most up to date log.
 */
export interface GetContainerLog {
    /** Id or name */
    server: string;
    /** The container name */
    container: string;
    /**
     * The number of lines of the log tail to include.
     * Default: 100.
     * Max: 5000.
     */
    tail: U64;
    /** Enable `--timestamps` */
    timestamps?: boolean;
}
/**
 * Gets a summary of data relating to all containers.
 * Response: [GetContainersSummaryResponse].
 *
 * Pre v2.3.0, called `GetDockerContainersSummary`
 */
export interface GetContainersSummary {
}
/** Response for [GetContainersSummary] */
export interface GetContainersSummaryResponse {
    /** The total number of Containers */
    total: number;
    /** The number of Containers with Running state */
    running: number;
    /** The number of Containers with Stopped or Paused or Created state */
    stopped: number;
    /** The number of Containers with Restarting or Dead state */
    unhealthy: number;
    /** The number of Containers with Unknown state */
    unknown: number;
}
/**
 * Get information about the Komodo Core API configuration.
 * Response: [GetCoreInfoResponse].
 */
export interface GetCoreInfo {
}
/** Response for [GetCoreInfo]. */
export interface GetCoreInfoResponse {
    /** The title assigned to this core api. */
    title: string;
    /** The monitoring interval of this core api. */
    monitoring_interval: Timelength;
    /** The webhook base url. */
    webhook_base_url: string;
    /** Whether transparent mode is enabled, which gives all users read access to all resources. */
    transparent_mode: boolean;
    /** Whether UI write access should be disabled */
    ui_write_disabled: boolean;
    /** Whether non admins can create resources */
    disable_non_admin_create: boolean;
    /** Whether confirm dialog should be disabled */
    disable_confirm_dialog: boolean;
    /** Whether to disable websocket automatic reconnect. */
    disable_websocket_reconnect: boolean;
    /** Whether to enable fancy toml highlighting. */
    enable_fancy_toml: boolean;
    /** TZ identifier Core is using, if manually set. */
    timezone: string;
    /** Public key for Core / Periphery authentication. */
    public_key: string;
    /** Default pagination limit for the UI to use. */
    default_pagination_limit: U64;
}
/**
 * Get a specific git provider account.
 * Response: [GetGitProviderAccountResponse].
 */
export interface GetGitProviderAccount {
    id: string;
}
/**
 * Paginated endpoint serving historical (timeseries) server stats for graphing.
 * Response: [GetHistoricalServerStatsResponse].
 */
export interface GetHistoricalServerStats {
    /** Id or name */
    server: string;
    /** The granularity of the data. */
    granularity: Timelength;
    /**
     * Page of historical data. Default is 0, which is the most recent data.
     * Use with the `next_page` field of the response.
     */
    page?: number;
}
/** A stack's usage at one point in time, kept in [SystemStatsRecord]. */
export interface StackUsage {
    /** The stack id */
    id: string;
    /** CPU in cores */
    cpu_cores?: number;
    /** Working set memory in bytes */
    mem_bytes?: number;
}
/** System stats stored on the database. */
export interface SystemStatsRecord {
    /** Unix timestamp in milliseconds */
    ts: I64;
    /** Server id */
    sid: string;
    /** Cpu usage percentage */
    cpu_perc: number;
    /** Load average (1m, 5m, 15m) */
    load_average?: SystemLoadAverage;
    /** Memory used in GB */
    mem_used_gb: number;
    /** Total memory in GB */
    mem_total_gb: number;
    /**
     * [2.3.0+]
     * Reclaimable page cache + buffers in GB.
     */
    mem_buff_cache_gb?: number;
    /**
     * [2.3.0+]
     * ZFS ARC cache in GB. 0 when ZFS is not present.
     */
    mem_zfs_arc_gb?: number;
    /**
     * [2.3.0+]
     * Total swap in GB.
     */
    swap_total_gb?: number;
    /**
     * [2.3.0+]
     * Used swap in GB.
     */
    swap_used_gb?: number;
    /** Disk used in GB */
    disk_used_gb: number;
    /** Total disk size in GB */
    disk_total_gb: number;
    /** Breakdown of individual disks, including their usage, total size, and mount point */
    disks: SingleDiskUsage[];
    /** Total network ingress in bytes */
    network_ingress_bytes?: number;
    /** Total network egress in bytes */
    network_egress_bytes?: number;
    /**
     * Usage of every running container on this agent, in a stack or
     * not. None when it could not be measured.
     */
    containers?: ContainerUsage;
    /** Usage of each of this agent's stacks that could be measured. */
    stacks?: StackUsage[];
}
/** Response to [GetHistoricalServerStats]. */
export interface GetHistoricalServerStatsResponse {
    /** The timeseries page of data. */
    stats: SystemStatsRecord[];
    /** If there is a next page of data, pass this to `page` to get it. */
    next_page?: number;
}
/**
 * Paginated endpoint serving the CPU and memory history of some
 * stacks, across every agent they ran on. A stack the user can't
 * read is left out. Response: [GetHistoricalStackStatsResponse].
 */
export interface GetHistoricalStackStats {
    /** Stack ids or names. At most 32. */
    stacks: string[];
    /** The granularity of the data. */
    granularity: Timelength;
    /**
     * Page of historical data. Default is 0, which is the most recent data.
     * Use with the `next_page` field of the response.
     */
    page?: number;
}
/**
 * The usage of some stacks at one point in time, collected from the
 * stats records of every agent they ran on.
 */
export interface StackStatsRecord {
    /** Unix timestamp in milliseconds */
    ts: I64;
    /** The usage of each requested stack recorded at `ts`. */
    stacks: StackUsage[];
}
/** Response to [GetHistoricalStackStats]. */
export interface GetHistoricalStackStatsResponse {
    /**
     * The timeseries page of data, newest first, one record per
     * timestamp with any readings.
     */
    stats: StackStatsRecord[];
    /** If there is a next page of data, pass this to `page` to get it. */
    next_page?: number;
}
/**
 * Get a specific image registry account.
 * Response: [GetImageRegistryAccountResponse].
 *
 * Pre v2.3.0, called `GetDockerRegistryAccount`
 */
export interface GetImageRegistryAccount {
    id: string;
}
/**
 * Get the Periphery information of the target server,
 * including the Periphery version and public key.
 * Response: [PeripheryInformation].
 */
export interface GetPeripheryInformation {
    /** Id or name */
    server: string;
}
/**
 * Gets the calling user's permission level on a specific resource.
 * Factors in any UserGroup's permissions they may be a part of.
 * Response: [PermissionLevel]
 */
export interface GetPermission {
    /** The target to get user permission on. */
    target: ResourceTarget;
}
/** Get a specific procedure. Response: [Procedure]. */
export interface GetProcedure {
    /** Id or name */
    procedure: string;
}
/** Get current action state for the procedure. Response: [ProcedureActionState]. */
export interface GetProcedureActionState {
    /** Id or name */
    procedure: string;
}
/**
 * Gets a summary of data relating to all procedures.
 * Response: [GetProceduresSummaryResponse].
 */
export interface GetProceduresSummary {
}
/** Response for [GetProceduresSummary]. */
export interface GetProceduresSummaryResponse {
    /** The total number of procedures. */
    total: number;
    /** The number of procedures with Ok state. */
    ok: number;
    /** The number of procedures currently running. */
    running: number;
    /** The number of procedures with failed state. */
    failed: number;
    /** The number of procedures with unknown state. */
    unknown: number;
}
/** Get a specific repo. Response: [Repo]. */
export interface GetRepo {
    /** Id or name */
    repo: string;
}
/** Get current action state for the repo. Response: [RepoActionState]. */
export interface GetRepoActionState {
    /** Id or name */
    repo: string;
}
/**
 * Gets a summary of data relating to all repos.
 * Response: [GetReposSummaryResponse].
 */
export interface GetReposSummary {
}
/** Response for [GetReposSummary] */
export interface GetReposSummaryResponse {
    /** The total number of repos */
    total: number;
    /** The number of repos with Ok state. */
    ok: number;
    /** The number of repos currently cloning. */
    cloning: number;
    /** The number of repos currently pulling. */
    pulling: number;
    /** The number of repos currently building. */
    building: number;
    /** The number of repos with failed state. */
    failed: number;
    /** The number of repos with unknown state. */
    unknown: number;
}
/** Find the attached resource for a container. Either Deployment or Stack. Response: [GetResourceMatchingContainerResponse]. */
export interface GetResourceMatchingContainer {
    /** Id or name */
    server: string;
    /** The container name */
    container: string;
}
/** Response for [GetResourceMatchingContainer]. Resource is either Deployment, Stack, or None. */
export interface GetResourceMatchingContainerResponse {
    resource?: ResourceTarget;
}
/** Get a specific sync. Response: [ResourceSync]. */
export interface GetResourceSync {
    /** Id or name */
    sync: string;
}
/** Get current action state for the sync. Response: [ResourceSyncActionState]. */
export interface GetResourceSyncActionState {
    /** Id or name */
    sync: string;
}
/**
 * Gets a summary of data relating to all syncs.
 * Response: [GetResourceSyncsSummaryResponse].
 */
export interface GetResourceSyncsSummary {
}
/** Response for [GetResourceSyncsSummary] */
export interface GetResourceSyncsSummaryResponse {
    /** The total number of syncs */
    total: number;
    /** The number of syncs with Ok state. */
    ok: number;
    /** The number of syncs currently syncing. */
    syncing: number;
    /** The number of syncs with pending updates */
    pending: number;
    /** The number of syncs with failed state. */
    failed: number;
    /** The number of syncs with unknown state. */
    unknown: number;
}
/** Get a specific server. Response: [Server]. */
export interface GetServer {
    /** Id or name */
    server: string;
}
/** Get current action state for the servers. Response: [ServerActionState]. */
export interface GetServerActionState {
    /** Id or name */
    server: string;
}
/** Get the state of the target server. Response: [GetServerStateResponse]. */
export interface GetServerState {
    /** Id or name */
    server: string;
}
/** The response for [GetServerState]. */
export interface GetServerStateResponse {
    /** The server status. */
    status: ServerState;
}
/**
 * Gets a summary of data relating to all servers.
 * Response: [GetServersSummaryResponse].
 */
export interface GetServersSummary {
}
/** Response for [GetServersSummary]. */
export interface GetServersSummaryResponse {
    /** The total number of servers. */
    total: I64;
    /** The number of healthy (`status: OK`) servers. */
    healthy: I64;
    /** The number of servers with warnings (e.g., version mismatch). */
    warning: I64;
    /** The number of unhealthy servers. */
    unhealthy: I64;
    /** The number of disabled servers. */
    disabled: I64;
}
/** Get a specific stack. Response: [Stack]. */
export interface GetStack {
    /** Id or name */
    stack: string;
}
/** Get current action state for the stack. Response: [StackActionState]. */
export interface GetStackActionState {
    /** Id or name */
    stack: string;
}
/**
 * Get a stack's logs. Filter down included services. Response: [GetStackLogResponse].
 *
 * Note. This call will hit the underlying server directly for most up to date log.
 */
export interface GetStackLog {
    /** Id or name */
    stack: string;
    /**
     * Filter the logs to only ones from specific services.
     * If empty, will include logs from all services.
     */
    services: string[];
    /**
     * The number of lines of the log tail to include.
     * Default: 100.
     * Max: 5000.
     */
    tail: U64;
    /** Enable `--timestamps` */
    timestamps?: boolean;
}
/**
 * Gets a summary of data relating to all syncs.
 * Response: [GetStacksSummaryResponse].
 */
export interface GetStacksSummary {
}
/** Response for [GetStacksSummary] */
export interface GetStacksSummaryResponse {
    /** The total number of stacks */
    total: number;
    /** The number of stacks with Running state. */
    running: number;
    /** The number of stacks with Stopped or Paused state. */
    stopped: number;
    /** The number of stacks with Down state. */
    down: number;
    /** The number of stacks with Unhealthy or Restarting or Dead or Created or Removing state. */
    unhealthy: number;
    /** The number of stacks with Unknown state. */
    unknown: number;
}
/**
 * Get the system information of the target server.
 * Response: [SystemInformation].
 */
export interface GetSystemInformation {
    /** Id or name */
    server: string;
}
/**
 * Get the system stats on the target server. Response: [SystemStats].
 *
 * Note. This does not hit the server directly. The stats come from an
 * in memory cache on the core, which hits the server periodically
 * to keep it up to date.
 */
export interface GetSystemStats {
    /** Id or name */
    server: string;
}
/** Get data for a specific tag. Response [Tag]. */
export interface GetTag {
    /** Id or name */
    tag: string;
}
/**
 * Get all data for the target update.
 * Response: [Update].
 */
export interface GetUpdate {
    /** The update id. */
    id: string;
}
/**
 * Get a specific user group by name or id.
 * Response: [UserGroup].
 */
export interface GetUserGroup {
    /** Name or Id */
    user_group: string;
}
/**
 * Gets the username of a specific user.
 * Response: [GetUsernameResponse]
 */
export interface GetUsername {
    /** The id of the user. */
    user_id: string;
}
/** Response for [GetUsername]. */
export interface GetUsernameResponse {
    /** The username of the user. */
    username: string;
    /** An optional icon for the user. */
    avatar?: string;
}
/**
 * Get the version of the Komodo Core API.
 * Response: [GetVersionResponse].
 */
export interface GetVersion {
}
/** Response for [GetVersion]. */
export interface GetVersionResponse {
    /** The version of the Komodo Core API. */
    version: string;
}
export interface LatestCommit {
    hash: string;
    message: string;
}
export declare enum ActionSortBy {
    /** Sort by name. Default. */
    Name = "Name",
    /** Sort by state. */
    State = "State",
    /** Sort by next scheduled run. */
    NextRun = "NextRun"
}
/** List actions matching optional query. Response: [ListActionsResponse]. */
export interface ListActions {
    /** optional structured query to filter actions. */
    query?: ActionQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name. Non-Name sorts are applied in memory
     * after querying all matching resources.
     */
    sort_by?: ActionSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
export declare enum AlerterSortBy {
    /** Sort by name. Default. */
    Name = "Name",
    /** Sort by endpoint type. */
    Type = "Type",
    /** Sort by enabled. */
    Enabled = "Enabled"
}
/** List alerters matching optional query. Response: [ListAlertersResponse]. */
export interface ListAlerters {
    /** Structured query to filter alerters. */
    query?: AlerterQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name. Non-Name sorts are applied in memory
     * after querying all matching resources.
     */
    sort_by?: AlerterSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
/**
 * Get a paginated list of alerts sorted by timestamp descending.
 * Response: [ListAlertsResponse].
 */
export interface ListAlerts {
    /**
     * Pass a custom mongo query to filter the alerts.
     *
     * ## Example JSON
     * ```json
     * {
     * "resolved": "false",
     * "level": "CRITICAL",
     * "$or": [
     * {
     * "target": {
     * "type": "Server",
     * "id": "6608bf89cb2a12b257ab6c09"
     * }
     * },
     * {
     * "target": {
     * "type": "Server",
     * "id": "660a5f60b74f90d5dae45fa3"
     * }
     * }
     * ]
     * }
     * ```
     * This will filter to only include open alerts that have CRITICAL level on those two servers.
     */
    query?: MongoDocument;
    /**
     * Retrieve older results by incrementing the page.
     * `page: 0` is default, and returns the most recent results.
     */
    page?: U64;
}
/** Response for [ListAlerts]. */
export interface ListAlertsResponse {
    alerts: Alert[];
    /**
     * If more alerts exist, the next page will be given here.
     * Otherwise it will be `null`
     */
    next_page?: I64;
}
export declare enum ContainerSortBy {
    /** Sort by container name. Default. */
    Name = "Name",
    /** Sort by host Server name. */
    Server = "Server",
    /** Sort by container state. */
    State = "State",
    /** Sort by image. */
    Image = "Image",
    /** Sort by first network. */
    Networks = "Networks",
    /** Sort by first port. */
    Ports = "Ports",
    /** Sort by first volume. */
    Volumes = "Volumes",
    /** Sort by CPU usage. Containers with no reading sort lowest. */
    Cpu = "Cpu",
    /** Sort by memory usage. Containers with no reading sort lowest. */
    Memory = "Memory"
}
/**
 * List all containers on the target servers.
 * Response: [ListAllContainersResponse].
 *
 * Pre v2.3.0, called `ListAllDockerContainers`
 */
export interface ListAllContainers {
    /** Filter by server id or name. */
    servers?: string[];
    /** Filter servers by tag. */
    tags?: string[];
    /**
     * Filter by container name.
     * Returned containers have names which contain all terms.
     */
    terms?: string[];
    /** Filter by container state. */
    state?: ContainerStateStatusEnum[];
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of containers per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name.
     */
    sort_by?: ContainerSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
/**
 * List all stack services part of the target stacks.
 * Response: [ListStackServicesResponse].
 */
export interface ListAllStackServices {
    /** Filter by stack name. */
    stacks?: string[];
    /** Filter stacks by tag. */
    tags?: string[];
    /**
     * Filter by service name.
     * Returned services have names which contain all terms.
     */
    terms?: string[];
    /** Filter by service state. */
    state?: StackServiceState[];
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of services per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/**
 * Gets list of api keys for the calling user.
 * Response: [ListApiKeysResponse]
 */
export interface ListApiKeys {
}
/**
 * **Admin only.**
 * Gets list of api keys for the user.
 * Will still fail if you call for a user_id that isn't a service user.
 * Response: [ListApiKeysForServiceUserResponse]
 */
export interface ListApiKeysForServiceUser {
    /** Id or username */
    user: string;
}
/**
 * List all containers on the target server.
 * Response: [ListContainersResponse].
 *
 * Pre v2.3.0, called `ListDockerContainers`
 */
export interface ListContainers {
    /** Id or name */
    server: string;
}
/** List actions matching optional query. Response: [ListFullActionsResponse]. */
export interface ListFullActions {
    /** optional structured query to filter actions. */
    query?: ActionQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/** List full alerters matching optional query. Response: [ListFullAlertersResponse]. */
export interface ListFullAlerters {
    /** Structured query to filter alerters. */
    query?: AlerterQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/** List procedures matching optional query. Response: [ListFullProceduresResponse]. */
export interface ListFullProcedures {
    /** optional structured query to filter procedures. */
    query?: ProcedureQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/** List repos matching optional query. Response: [ListFullReposResponse]. */
export interface ListFullRepos {
    /** optional structured query to filter repos. */
    query?: RepoQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/** List syncs matching optional query. Response: [ListFullResourceSyncsResponse]. */
export interface ListFullResourceSyncs {
    /** optional structured query to filter syncs. */
    query?: ResourceSyncQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/** List servers matching optional query. Response: [ListFullServersResponse]. */
export interface ListFullServers {
    /** optional structured query to filter servers. */
    query?: ServerQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/** List stacks matching optional query. Response: [ListFullStacksResponse]. */
export interface ListFullStacks {
    /** optional structured query to filter stacks. */
    query?: StackQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
}
/**
 * List git provider accounts matching optional query.
 * Response: [ListGitProviderAccountsResponse].
 */
export interface ListGitProviderAccounts {
    /** Optionally filter by accounts with a specific domain. */
    domain?: string;
    /** Optionally filter by accounts with a specific username. */
    username?: string;
}
/**
 * List the git providers available in Core / Periphery config files.
 * Response: [ListGitProvidersFromConfigResponse].
 *
 * Includes:
 * - providers in core config
 * - providers configured on builds, repos, syncs
 * - providers on the optional Server or Builder
 */
export interface ListGitProvidersFromConfig {
    /**
     * Accepts an optional Server or Builder target to expand the core list with
     * providers available on that specific resource.
     */
    target?: ResourceTarget;
}
/**
 * List the image registry providers available in Core / Periphery config files.
 * Response: [ListImageRegistriesFromConfigResponse].
 *
 * Includes:
 * - registries in core config
 * - registries configured on builds, deployments
 * - registries on the optional Server or Builder
 *
 * Pre v2.3.0, called `ListDockerRegistriesFromConfig`
 */
export interface ListImageRegistriesFromConfig {
    /**
     * Accepts an optional Server or Builder target to expand the core list with
     * providers available on that specific resource.
     */
    target?: ResourceTarget;
}
/**
 * List image registry accounts matching optional query.
 * Response: [ListImageRegistryAccountsResponse].
 *
 * Pre v2.3.0, called `ListDockerRegistryAccounts`
 */
export interface ListImageRegistryAccounts {
    /** Optionally filter by accounts with a specific domain. */
    domain?: string;
    /** Optionally filter by accounts with a specific username. */
    username?: string;
}
/**
 * **Admin only.** Gets list of onboarding keys.
 * Response: [ListOnboardingKeysResponse]
 */
export interface ListOnboardingKeys {
}
/**
 * List permissions for the calling user.
 * Does not include any permissions on UserGroups they may be a part of.
 * Response: [ListPermissionsResponse]
 */
export interface ListPermissions {
}
export declare enum ProcedureSortBy {
    /** Sort by name. Default. */
    Name = "Name",
    /** Sort by state. */
    State = "State",
    /** Sort by next scheduled run. */
    NextRun = "NextRun"
}
/** List procedures matching optional query. Response: [ListProceduresResponse]. */
export interface ListProcedures {
    /** optional structured query to filter procedures. */
    query?: ProcedureQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name. Non-Name sorts are applied in memory
     * after querying all matching resources.
     */
    sort_by?: ProcedureSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
export declare enum RepoSortBy {
    /** Sort by name. Default. */
    Name = "Name",
    /** Sort by the git repo. */
    Repo = "Repo",
    /** Sort by branch. */
    Branch = "Branch",
    /** Sort by state. */
    State = "State"
}
/** List repos matching optional query. Response: [ListReposResponse]. */
export interface ListRepos {
    /** optional structured query to filter repos. */
    query?: RepoQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name. Non-Name sorts are applied in memory
     * after querying all matching resources.
     */
    sort_by?: RepoSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
export declare enum ResourceSyncSortBy {
    /** Sort by name. Default. */
    Name = "Name",
    /** Sort by source repo. */
    Source = "Source",
    /** Sort by branch. */
    Branch = "Branch",
    /** Sort by state. */
    State = "State"
}
/** List syncs matching optional query. Response: [ListResourceSyncsResponse]. */
export interface ListResourceSyncs {
    /** optional structured query to filter syncs. */
    query?: ResourceSyncQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name. Non-Name sorts are applied in memory
     * after querying all matching resources.
     */
    sort_by?: ResourceSyncSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
export declare enum ScheduleSortBy {
    /** Sort by target name. Default. */
    Name = "Name",
    /** Sort by the schedule expression. */
    Schedule = "Schedule",
    /** Sort by next scheduled run. */
    NextRun = "NextRun",
    /** Sort by enabled. */
    Enabled = "Enabled"
}
/**
 * List configured schedules.
 * Response: [ListSchedulesResponse].
 */
export interface ListSchedules {
    /** Pass Vec of tag ids or tag names */
    tags?: string[];
    /** 'All' or 'Any' */
    tag_behavior?: TagQueryBehavior;
    /**
     * Filter by target name.
     * Returned schedules have names which contain all terms.
     */
    terms?: string[];
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of schedules per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name.
     */
    sort_by?: ScheduleSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
export declare enum ServerSortBy {
    /** Sort by name. Default. */
    Name = "Name",
    /** Sort by region. */
    Region = "Region",
    /** Sort by periphery version. */
    Version = "Version",
    /** Sort by state. */
    State = "State",
    /** Sort by current cpu usage percentage. */
    Cpu = "Cpu",
    /** Sort by current memory usage percentage. */
    Memory = "Memory",
    /** Sort by current disk usage percentage. */
    Disk = "Disk",
    /** Sort by current 1m load average. */
    LoadAverage = "LoadAverage",
    /** Sort by current network usage (ingress + egress). */
    Network = "Network"
}
/** List servers matching optional query. Response: [ListServersResponse]. */
export interface ListServers {
    /** optional structured query to filter servers. */
    query?: ServerQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name. Non-Name sorts are applied in memory
     * after querying all matching resources.
     */
    sort_by?: ServerSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
/**
 * List the images the stack's deployed `.build` units make, with when
 * the Server built each. Response: [ListStackBuildImagesResponse].
 *
 * Note. This call asks the Server directly.
 */
export interface ListStackBuildImages {
    /** Id or name */
    stack: string;
}
/** Lists a specific stacks services (the containers). Response: [ListStackServicesResponse]. */
export interface ListStackServices {
    /** Id or name */
    stack: string;
}
export declare enum StackSortBy {
    Name = "Name",
    Source = "Source",
    Host = "Host",
    State = "State",
    /** Stack CPU usage. Stacks with no reading sort lowest. */
    Cpu = "Cpu",
    /** Stack memory usage. Stacks with no reading sort lowest. */
    Memory = "Memory"
}
/** List stacks matching optional query. Response: [ListStacksResponse]. */
export interface ListStacks {
    /** optional structured query to filter stacks. */
    query?: StackQuery;
    /**
     * Retrieve more results by incrementing the page.
     * `page: 0` is default.
     */
    page?: U64;
    /**
     * Set the limit for number of resources per-page.
     * If not provided, uses the Core config
     * `default_pagination_limit` (default: 30).
     *
     * Passing `limit: 0` returns all results (unlimited).
     *
     * Note: the page logic relies on this being consistent
     * across queries for more pages.
     */
    limit?: U64;
    /**
     * Sort the results by this field.
     * Defaults to Name. Non-Name sorts are applied in memory
     * after querying all matching resources.
     */
    sort_by?: StackSortBy;
    /** Reverse the sort direction. */
    sort_desc?: boolean;
}
/**
 * List the processes running on the target server.
 * Response: [ListSystemProcessesResponse].
 *
 * Note. This does not hit the server directly. The procedures come from an
 * in memory cache on the core, which hits the server periodically
 * to keep it up to date.
 */
export interface ListSystemProcesses {
    /** Id or name */
    server: string;
}
/**
 * List data for tags matching optional mongo query.
 * Response: [ListTagsResponse].
 */
export interface ListTags {
    query?: MongoDocument;
}
/**
 * Paginated endpoint for updates matching optional query.
 * More recent updates will be returned first.
 */
export interface ListUpdates {
    /** An optional mongo query to filter the updates. */
    query?: MongoDocument;
    /**
     * Page of updates. Default is 0, which is the most recent data.
     * Use with the `next_page` field of the response.
     */
    page?: number;
}
/** Minimal representation of an action performed by Komodo. */
export interface UpdateListItem {
    /** The id of the update */
    id: string;
    /** Which operation was run */
    operation: Operation;
    /** The starting time of the operation */
    start_ts: I64;
    /** Whether the operation was successful */
    success: boolean;
    /** The username of the user performing update */
    username: string;
    /**
     * The user id that triggered the update.
     *
     * Also can take these values for operations triggered automatically:
     * - `Procedure`: The operation was triggered as part of a procedure run
     * - `Github`: The operation was triggered by a github webhook
     * - `Auto Redeploy`: The operation (always `Deploy`) was triggered by an attached build finishing.
     */
    operator: string;
    /** The target resource to which this update refers */
    target: ResourceTarget;
    /**
     * The status of the update
     * - `Queued`
     * - `InProgress`
     * - `Complete`
     */
    status: UpdateStatus;
    /** An optional version on the update, ie build version or deployed version. */
    version?: Version;
    /** Some unstructured, operation specific data. Not for general usage. */
    other_data?: string;
}
/** Response for [ListUpdates]. */
export interface ListUpdatesResponse {
    /** The page of updates, sorted by timestamp descending. */
    updates: UpdateListItem[];
    /** If there is a next page of data, pass this to `page` to get it. */
    next_page?: number;
}
/**
 * List all user groups which user can see. Response: [ListUserGroupsResponse].
 *
 * Admins can see all user groups,
 * and users can see user groups to which they belong.
 */
export interface ListUserGroups {
}
/**
 * List permissions for a specific user. **Admin only**.
 * Response: [ListUserTargetPermissionsResponse]
 */
export interface ListUserTargetPermissions {
    /** Specify either a user or a user group. */
    user_target: UserTarget;
}
export declare enum ServiceUserQueryBehavior {
    /** Include service users in results. Default. */
    Include = "Include",
    /** Exclude service users from results. */
    Exclude = "Exclude",
    /** Only include service users in results. */
    Only = "Only"
}
/**
 * **Admin only.**
 * Gets list of Komodo users.
 * Response: [ListUsersResponse]
 */
export interface ListUsers {
    /**
     * Service user query options:
     * - Include (default)
     * - Exclude
     * - Only
     */
    service_users?: ServiceUserQueryBehavior;
}
/** Configuration for a Ntfy alerter. */
export interface NtfyAlerterEndpoint {
    /** The ntfy topic URL */
    url: string;
    /**
     * Optional E-Mail Address to enable ntfy email notifications.
     * SMTP must be configured on the ntfy server.
     */
    email?: string;
}
/**
 * Removes the images on the target server that no container uses and
 * no installed quadlet unit names. Response: [Update].
 *
 * Quadlet removes a container when it stops, so the image of a stopped
 * unit, or of a one-shot a timer starts, is kept for its next start.
 */
export interface PruneImages {
    /** Id or name */
    server: string;
}
/**
 * Prunes the podman system on the target server, including volumes.
 * Response: [Update].
 *
 * 1. Runs `podman system prune -f --volumes`.
 * 2. Removes images as [PruneImages] does.
 */
export interface PruneSystem {
    /** Id or name */
    server: string;
}
/**
 * Pulls the target repo. Response: [Update].
 *
 * Note. Repo must have server attached at `server_id`.
 *
 * 1. Pulls the repo on the target server using `git pull`.
 * 2. If `on_pull` is specified, it will be executed after the pull is complete.
 */
export interface PullRepo {
    /** Id or name */
    repo: string;
}
/** Pulls images for the target stack. `docker compose pull`. Response: [Update] */
export interface PullStack {
    /** Id or name */
    stack: string;
    /**
     * Filter to only pull specific services.
     * If empty, will pull all services.
     */
    services?: string[];
}
/**
 * Push a resource to the front of the users 10 most recently viewed resources.
 * Response: [NoData].
 */
export interface PushRecentlyViewed {
    /** The target to push. */
    resource: ResourceTarget;
}
/** Configuration for a Pushover alerter. */
export interface PushoverAlerterEndpoint {
    /** The pushover URL including application and user tokens in parameters. */
    url: string;
}
/** Trigger a refresh of the cached latest hash and message. */
export interface RefreshRepoCache {
    /** Id or name */
    repo: string;
}
/** Trigger a refresh of the computed diff logs for view. Response: [ResourceSync] */
export interface RefreshResourceSyncPending {
    /** Id or name */
    sync: string;
}
/**
 * Trigger a refresh of the cached compose file contents.
 * Refreshes:
 * - Whether the remote file is missing
 * - The latest json, and for repos, the remote contents, hash, and message.
 */
export interface RefreshStackCache {
    /** Id or name */
    stack: string;
}
/** **Admin only.** Remove a user from a user group. Response: [UserGroup] */
export interface RemoveUserFromUserGroup {
    /** The name or id of UserGroup that user should be removed from. */
    user_group: string;
    /** The id or username of the user to remove */
    user: string;
}
/**
 * Rename the Action at id to the given name.
 * Response: [Update].
 */
export interface RenameAction {
    /** The id or name of the Action to rename. */
    id: string;
    /** The new name. */
    name: string;
}
/**
 * Rename the Alerter at id to the given name.
 * Response: [Update].
 */
export interface RenameAlerter {
    /** The id or name of the Alerter to rename. */
    id: string;
    /** The new name. */
    name: string;
}
/**
 * Rename the Procedure at id to the given name.
 * Response: [Update].
 */
export interface RenameProcedure {
    /** The id or name of the Procedure to rename. */
    id: string;
    /** The new name. */
    name: string;
}
/**
 * Rename the Repo at id to the given name.
 * Response: [Update].
 */
export interface RenameRepo {
    /** The id or name of the Repo to rename. */
    id: string;
    /** The new name. */
    name: string;
}
/**
 * Rename the ResourceSync at id to the given name.
 * Response: [Update].
 */
export interface RenameResourceSync {
    /** The id or name of the ResourceSync to rename. */
    id: string;
    /** The new name. */
    name: string;
}
/**
 * Rename an Server to the given name.
 * Response: [Update].
 */
export interface RenameServer {
    /** The id or name of the Server to rename. */
    id: string;
    /** The new name. */
    name: string;
}
/** Rename the stack at id to the given name. Response: [Update]. */
export interface RenameStack {
    /** The id of the stack to rename. */
    id: string;
    /** The new name. */
    name: string;
}
/** Rename a tag at id. Response: [Tag]. */
export interface RenameTag {
    /** The id of the tag to rename. */
    id: string;
    /** The new name of the tag. */
    name: string;
}
/** **Admin only.** Rename a user group. Response: [UserGroup] */
export interface RenameUserGroup {
    /** The id of the UserGroup */
    id: string;
    /** The new name for the UserGroup */
    name: string;
}
export declare enum DefaultRepoFolder {
    /** /${root_directory}/stacks */
    Stacks = "Stacks",
    /** /${root_directory}/repos */
    Repos = "Repos",
    /**
     * If the repo is only cloned
     * in the core repo cache (resource sync),
     * this isn't relevant.
     */
    NotApplicable = "NotApplicable"
}
export interface RepoExecutionArgs {
    /** Resource name (eg Build name, Repo name) */
    name: string;
    /** Git provider domain. Default: `github.com` */
    provider: string;
    /** Use https (vs http). */
    https: boolean;
    /** Configure the account used to access repo (if private) */
    account?: string;
    /**
     * Full repo identifier. {namespace}/{repo_name}
     * Its optional to force checking and produce error if not defined.
     */
    repo?: string;
    /** Git Branch. Default: `main` */
    branch: string;
    /** Specific commit hash. Optional */
    commit?: string;
    /** The clone destination path */
    destination?: string;
    /**
     * The default folder to use.
     * Depends on the resource type.
     */
    default_folder: DefaultRepoFolder;
}
export interface RepoExecutionResponse {
    /** Response logs */
    logs: Log[];
    /** Absolute path to the repo root on the host. */
    path: string;
    /** Latest short commit hash, if it could be retrieved */
    commit_hash?: string;
    /** Latest commit message, if it could be retrieved */
    commit_message?: string;
}
/** Restarts the target stack. `docker compose restart`. Response: [Update] */
export interface RestartStack {
    /** Id or name */
    stack: string;
    /**
     * Filter to only restart specific services.
     * If empty, will restart all services.
     */
    services?: string[];
}
/**
 * **Admin only.** Rotates all connected Server keys.
 * Response: [Update]. Alias: `rotate-keys`.
 */
export interface RotateAllServerKeys {
}
/**
 * **Admin only.** Rotates the Core private key,
 * and all Server public keys.
 * Response: [Update].
 *
 * If any Server is `NotOk`, this will fail.
 * To proceed anyways, pass `force: true`.
 */
export interface RotateCoreKeys {
    /**
     * Force the rotation to proceed even if a Server is `NotOk`.
     * The Core Public Key in Periphery config may have to be updated manually.
     * (alias: `f`)
     */
    force?: boolean;
}
/**
 * Rotates the private / public keys for the server.
 * Response: [Update]
 */
export interface RotateServerKeys {
    /** Server Id or name */
    server: string;
}
/** Runs the target Action. Response: [Update] */
export interface RunAction {
    /** Id or name */
    action: string;
    /**
     * Custom arguments which are merged on top of the default arguments.
     * CLI Format: `"VAR1=val1&VAR2=val2"`
     *
     * Webhook-triggered actions use this to pass WEBHOOK_BRANCH and WEBHOOK_BODY.
     */
    args?: JsonObject;
}
/** Runs the target Procedure. Response: [Update] */
export interface RunProcedure {
    /** Id or name */
    procedure: string;
}
/** Runs the target resource sync. Response: [Update] */
export interface RunSync {
    /** Id or name */
    sync: string;
    /**
     * Only execute sync on a specific resource type.
     * Combine with `resource_id` to specify resource.
     */
    resource_type?: ResourceTarget["type"];
    /**
     * Only execute sync on a specific resources.
     * Combine with `resource_type` to specify resources.
     * Supports name or id.
     */
    resources?: string[];
}
export declare enum SearchCombinator {
    Or = "Or",
    And = "And"
}
/**
 * Search the container log's tail using `grep`. All lines go to stdout.
 * Response: [Log].
 *
 * Note. This call will hit the underlying server directly for most up to date log.
 */
export interface SearchContainerLog {
    /** Id or name */
    server: string;
    /** The container name */
    container: string;
    /** The terms to search for. */
    terms: string[];
    /**
     * When searching for multiple terms, can use `AND` or `OR` combinator.
     *
     * - `AND`: Only include lines with **all** terms present in that line.
     * - `OR`: Include lines that have one or more matches in the terms.
     */
    combinator?: SearchCombinator;
    /** Invert the results, ie return all lines that DON'T match the terms / combinator. */
    invert?: boolean;
    /** Enable `--timestamps` */
    timestamps?: boolean;
}
/**
 * Search the stack log's tail using `grep`. All lines go to stdout.
 * Response: [SearchStackLogResponse].
 *
 * Note. This call will hit the underlying server directly for most up to date log.
 */
export interface SearchStackLog {
    /** Id or name */
    stack: string;
    /**
     * Filter the logs to only ones from specific services.
     * If empty, will include logs from all services.
     */
    services: string[];
    /** The terms to search for. */
    terms: string[];
    /**
     * When searching for multiple terms, can use `AND` or `OR` combinator.
     *
     * - `AND`: Only include lines with **all** terms present in that line.
     * - `OR`: Include lines that have one or more matches in the terms.
     */
    combinator?: SearchCombinator;
    /** Invert the results, ie return all lines that DON'T match the terms / combinator. */
    invert?: boolean;
    /** Enable `--timestamps` */
    timestamps?: boolean;
}
/**
 * Send a custom alert message to configured Alerters. Response: [Update].
 * Alias: `alert`
 */
export interface SendAlert {
    /** The alert level. */
    level?: SeverityLevel;
    /** The alert message. Required. */
    message: string;
    /** The alert details. Optional. */
    details?: string;
    /**
     * Specific alerter names or ids.
     * If empty / not passed, sends to all configured alerters
     * with the `Custom` alert type whitelisted / not blacklisted.
     */
    alerters?: string[];
}
/** The health of a part of the server. */
export interface ServerHealthState {
    level: SeverityLevel;
    /** Whether the health is good enough to close an open alert. */
    should_close_alert: boolean;
}
/** Summary of the health of the server. */
export interface ServerHealth {
    cpu: ServerHealthState;
    mem: ServerHealthState;
    disks: Record<string, ServerHealthState>;
}
/**
 * **Admin only.** Set `everyone` property of User Group.
 * Response: [UserGroup]
 */
export interface SetEveryoneUserGroup {
    /** Id or name. */
    user_group: string;
    /** Whether this user group applies to everyone. */
    everyone: boolean;
}
/**
 * Set the time the calling user most recently opened the UI updates dropdown.
 * Used for unseen notification dot.
 * Response: [NoData]
 */
export interface SetLastSeenUpdate {
}
/**
 * **Admin only.** Completely override the users in the group.
 * Response: [UserGroup]
 */
export interface SetUsersInUserGroup {
    /** Id or name. */
    user_group: string;
    /** The user ids or usernames to hard set as the group's users. */
    users: string[];
}
/** Info for network interface usage. */
export interface SingleNetworkInterfaceUsage {
    /** The network interface name */
    name: string;
    /** The ingress in bytes */
    ingress_bytes: number;
    /** The egress in bytes */
    egress_bytes: number;
}
/** Configuration for a Slack alerter. */
export interface SlackAlerterEndpoint {
    /** The Slack app webhook url */
    url: string;
}
/** Sleeps for the specified time. */
export interface Sleep {
    duration_ms?: I64;
}
/** Starts the target stack. `docker compose start`. Response: [Update] */
export interface StartStack {
    /** Id or name */
    stack: string;
    /**
     * Filter to only start specific services.
     * If empty, will start all services.
     */
    services?: string[];
}
/** Stops the target stack. `docker compose stop`. Response: [Update] */
export interface StopStack {
    /** Id or name */
    stack: string;
    /**
     * Filter to only stop specific services.
     * If empty, will stop all services.
     */
    services?: string[];
}
/** Tests an Alerters ability to reach the configured endpoint. Response: [Update] */
export interface TestAlerter {
    /** Name or id */
    alerter: string;
}
/** Info for the all system disks combined. */
export interface TotalDiskUsage {
    /** Used portion in GB */
    used_gb: number;
    /** Total size in GB */
    total_gb: number;
}
/**
 * Update the action at the given id, and return the updated action.
 * Response: [Action].
 *
 * Note. This method updates only the fields which are set in the [_PartialActionConfig],
 * effectively merging diffs into the final document.
 * This is helpful when multiple users are using
 * the same resources concurrently by ensuring no unintentional
 * field changes occur from out of date local state.
 */
export interface UpdateAction {
    /** The id of the action to update. */
    id: string;
    /** The partial config update to apply. */
    config: _PartialActionConfig;
}
/**
 * Update the alerter at the given id, and return the updated alerter. Response: [Alerter].
 *
 * Note. This method updates only the fields which are set in the [PartialAlerterConfig][crate::entities::alerter::PartialAlerterConfig],
 * effectively merging diffs into the final document. This is helpful when multiple users are using
 * the same resources concurrently by ensuring no unintentional
 * field changes occur from out of date local state.
 */
export interface UpdateAlerter {
    /** The id of the alerter to update. */
    id: string;
    /** The partial config update to apply. */
    config: _PartialAlerterConfig;
}
/**
 * **Admin only.** Update a git provider account.
 * Response: [GitProviderAccount].
 */
export interface UpdateGitProviderAccount {
    /** The id of the git provider account to update. */
    id: string;
    /** The partial git provider account. */
    account: _PartialGitProviderAccount;
}
/**
 * **Admin only.** Update a image registry account.
 * Response: [ImageRegistryAccount].
 *
 * Pre v2.3.0, called `UpdateDockerRegistryAccount`
 */
export interface UpdateImageRegistryAccount {
    /** The id of the image registry to update */
    id: string;
    /** The partial image registry account. */
    account: _PartialImageRegistryAccount;
}
/**
 * **Admin only.** Update an onboarding key.
 * Response: The updated [OnboardingKey].
 */
export interface UpdateOnboardingKey {
    /** The onboarding public key. */
    public_key: string;
    /** Update the key enabled state. */
    enabled?: boolean;
    /** Update the key name */
    name?: string;
    /** Update the onboarding key expire time. */
    expires?: I64;
    /** Update the tags */
    tags?: string[];
    /**
     * Allows the Onboarding Key to be used to:
     *
     * 1. Enable a disabled Server
     * 2. Update existing Server's public keys.
     */
    privileged?: boolean;
    /** Update the copy server */
    copy_server?: string;
}
/**
 * **Admin only.** Update a user or user groups base permission level on a resource type.
 * Response: [NoData].
 */
export interface UpdatePermissionOnResourceType {
    /** Specify the user or user group. */
    user_target: UserTarget;
    /** The resource type: eg. Server, Build, Deployment, etc. */
    resource_type: ResourceTarget["type"];
    /** The base permission level. */
    permission: PermissionLevelAndSpecifics | PermissionLevel;
}
/**
 * **Admin only.** Update a user or user groups permission on a resource.
 * Response: [NoData].
 */
export interface UpdatePermissionOnTarget {
    /** Specify the user or user group. */
    user_target: UserTarget;
    /** Specify the target resource. */
    resource_target: ResourceTarget;
    /** Specify the permission level. */
    permission: PermissionLevelAndSpecifics | PermissionLevel;
}
/**
 * Update the procedure at the given id, and return the updated procedure.
 * Response: [Procedure].
 *
 * Note. This method updates only the fields which are set in the [_PartialProcedureConfig],
 * effectively merging diffs into the final document.
 * This is helpful when multiple users are using
 * the same resources concurrently by ensuring no unintentional
 * field changes occur from out of date local state.
 */
export interface UpdateProcedure {
    /** The id of the procedure to update. */
    id: string;
    /** The partial config update. */
    config: _PartialProcedureConfig;
}
/**
 * Update the repo at the given id, and return the updated repo.
 * Response: [Repo].
 *
 * Note. If the attached server for the repo changes,
 * the repo will be deleted / cleaned up on the old server.
 *
 * Note. This method updates only the fields which are set in the [_PartialRepoConfig],
 * effectively merging diffs into the final document.
 * This is helpful when multiple users are using
 * the same resources concurrently by ensuring no unintentional
 * field changes occur from out of date local state.
 */
export interface UpdateRepo {
    /** The id of the repo to update. */
    id: string;
    /** The partial config update to apply. */
    config: _PartialRepoConfig;
}
/**
 * Update a resources common meta fields.
 * - description
 * - template
 * - tags
 * Response: [NoData].
 */
export interface UpdateResourceMeta {
    /** The target resource to set update meta. */
    target: ResourceTarget;
    /**
     * New description to set,
     * or null for no update
     */
    description?: string;
    /**
     * New template value (true or false),
     * or null for no update
     */
    template?: boolean;
    /**
     * The exact tags to set,
     * or null for no update
     */
    tags?: string[];
}
/**
 * Update the sync at the given id, and return the updated sync.
 * Response: [ResourceSync].
 *
 * Note. This method updates only the fields which are set in the [_PartialResourceSyncConfig],
 * effectively merging diffs into the final document.
 * This is helpful when multiple users are using
 * the same resources concurrently by ensuring no unintentional
 * field changes occur from out of date local state.
 */
export interface UpdateResourceSync {
    /** The id of the sync to update. */
    id: string;
    /** The partial config update to apply. */
    config: _PartialResourceSyncConfig;
}
/**
 * Update the server at the given id, and return the updated server.
 * Response: [Server].
 *
 * Note. This method updates only the fields which are set in the [_PartialServerConfig],
 * effectively merging diffs into the final document.
 * This is helpful when multiple users are using
 * the same resources concurrently by ensuring no unintentional
 * field changes occur from out of date local state.
 */
export interface UpdateServer {
    /** The id or name of the server to update. */
    id: string;
    /** The partial config update to apply. */
    config: _PartialServerConfig;
}
/**
 * Updates the Server with an explicit Public Key.
 * Response: [Update]
 */
export interface UpdateServerPublicKey {
    /** Server Id or name */
    server: string;
    /** Spki base64 public key */
    public_key: string;
}
/**
 * **Admin only.** Update a service user's description.
 * Response: [User].
 */
export interface UpdateServiceUserDescription {
    /** The service user's username */
    username: string;
    /** A new description for the service user. */
    description: string;
}
/**
 * Update the stack at the given id, and return the updated stack.
 * Response: [Stack].
 *
 * Note. If the attached server for the stack changes,
 * the stack will be deleted / cleaned up on the old server.
 *
 * Note. This method updates only the fields which are set in the [_PartialStackConfig],
 * merging diffs into the final document.
 * This is helpful when multiple users are using
 * the same resources concurrently by ensuring no unintentional
 * field changes occur from out of date local state.
 */
export interface UpdateStack {
    /** The id of the Stack to update. */
    id: string;
    /** The partial config update to apply. */
    config: _PartialStackConfig;
}
/** Update color for tag. Response: [Tag]. */
export interface UpdateTagColor {
    /** The name or id of the tag to update. */
    tag: string;
    /** The new color for the tag. */
    color: TagColor;
}
/**
 * **Super Admin only.** Update's whether a user is admin.
 * Response: [NoData].
 */
export interface UpdateUserAdmin {
    /** The target user. */
    user_id: string;
    /** Whether user should be admin. */
    admin: boolean;
}
/**
 * **Admin only.** Update a user's "base" permissions, eg. "enabled".
 * Response: [NoData].
 */
export interface UpdateUserBasePermissions {
    /** The target user. */
    user_id: string;
    /** If specified, will update users enabled state. */
    enabled?: boolean;
    /** If specified, will update user's ability to create servers. */
    create_servers?: boolean;
    /** If specified, will update user's ability to create builds. */
    create_builds?: boolean;
}
/** Write to the sync toml file contents. Response: [Update]. */
export interface WriteSyncFileContents {
    /** The name or id of the target Sync. */
    sync: string;
    /**
     * If this file was under a resource folder, this will be the folder.
     * Otherwise, it should be empty string.
     */
    resource_path: string;
    /** The file path relative to the resource path. */
    file_path: string;
    /** The contents to write. */
    contents: string;
}
/** Days of the week */
export declare enum DayOfWeek {
    Monday = "Monday",
    Tuesday = "Tuesday",
    Wednesday = "Wednesday",
    Thursday = "Thursday",
    Friday = "Friday",
    Saturday = "Saturday",
    Sunday = "Sunday"
}
export type ExecuteRequest = {
    type: "DeployStack";
    params: DeployStack;
} | {
    type: "BatchDeployStack";
    params: BatchDeployStack;
} | {
    type: "DeployStackIfChanged";
    params: DeployStackIfChanged;
} | {
    type: "BatchDeployStackIfChanged";
    params: BatchDeployStackIfChanged;
} | {
    type: "PullStack";
    params: PullStack;
} | {
    type: "BatchPullStack";
    params: BatchPullStack;
} | {
    type: "StartStack";
    params: StartStack;
} | {
    type: "RestartStack";
    params: RestartStack;
} | {
    type: "StopStack";
    params: StopStack;
} | {
    type: "DestroyStack";
    params: DestroyStack;
} | {
    type: "BatchDestroyStack";
    params: BatchDestroyStack;
} | {
    type: "CloneRepo";
    params: CloneRepo;
} | {
    type: "BatchCloneRepo";
    params: BatchCloneRepo;
} | {
    type: "PullRepo";
    params: PullRepo;
} | {
    type: "BatchPullRepo";
    params: BatchPullRepo;
} | {
    type: "RunProcedure";
    params: RunProcedure;
} | {
    type: "BatchRunProcedure";
    params: BatchRunProcedure;
} | {
    type: "CancelProcedure";
    params: CancelProcedure;
} | {
    type: "RunAction";
    params: RunAction;
} | {
    type: "BatchRunAction";
    params: BatchRunAction;
} | {
    type: "CancelAction";
    params: CancelAction;
} | {
    type: "RunSync";
    params: RunSync;
} | {
    type: "TestAlerter";
    params: TestAlerter;
} | {
    type: "SendAlert";
    params: SendAlert;
} | {
    type: "PruneImages";
    params: PruneImages;
} | {
    type: "PruneSystem";
    params: PruneSystem;
} | {
    type: "ClearRepoCache";
    params: ClearRepoCache;
} | {
    type: "BackupCoreDatabase";
    params: BackupCoreDatabase;
} | {
    type: "RotateAllServerKeys";
    params: RotateAllServerKeys;
} | {
    type: "RotateCoreKeys";
    params: RotateCoreKeys;
};
/**
 * One representative IANA zone for each distinct base UTC offset in the tz database.
 * https://en.wikipedia.org/wiki/List_of_tz_database_time_zones.
 *
 * The `serde`/`strum` renames ensure the canonical identifier is used
 * when serializing or parsing from a string such as `"Etc/UTC"`.
 */
export declare enum IanaTimezone {
    /** UTC−12:00 */
    EtcGmtMinus12 = "Etc/GMT+12",
    /** UTC−11:00 */
    PacificPagoPago = "Pacific/Pago_Pago",
    /** UTC−10:00 */
    PacificHonolulu = "Pacific/Honolulu",
    /** UTC−09:30 */
    PacificMarquesas = "Pacific/Marquesas",
    /** UTC−09:00 */
    AmericaAnchorage = "America/Anchorage",
    /** UTC−08:00 */
    AmericaLosAngeles = "America/Los_Angeles",
    /** UTC−07:00 */
    AmericaDenver = "America/Denver",
    /** UTC−06:00 */
    AmericaChicago = "America/Chicago",
    /** UTC−05:00 */
    AmericaNewYork = "America/New_York",
    /** UTC−04:00 */
    AmericaHalifax = "America/Halifax",
    /** UTC−03:30 */
    AmericaStJohns = "America/St_Johns",
    /** UTC−03:00 */
    AmericaSaoPaulo = "America/Sao_Paulo",
    /** UTC−02:00 */
    AmericaNoronha = "America/Noronha",
    /** UTC−01:00 */
    AtlanticAzores = "Atlantic/Azores",
    /** UTC±00:00 */
    EtcUtc = "Etc/UTC",
    /** UTC+01:00 */
    EuropeBerlin = "Europe/Berlin",
    /** UTC+02:00 */
    EuropeBucharest = "Europe/Bucharest",
    /** UTC+03:00 */
    EuropeMoscow = "Europe/Moscow",
    /** UTC+03:30 */
    AsiaTehran = "Asia/Tehran",
    /** UTC+04:00 */
    AsiaDubai = "Asia/Dubai",
    /** UTC+04:30 */
    AsiaKabul = "Asia/Kabul",
    /** UTC+05:00 */
    AsiaKarachi = "Asia/Karachi",
    /** UTC+05:30 */
    AsiaKolkata = "Asia/Kolkata",
    /** UTC+05:45 */
    AsiaKathmandu = "Asia/Kathmandu",
    /** UTC+06:00 */
    AsiaDhaka = "Asia/Dhaka",
    /** UTC+06:30 */
    AsiaYangon = "Asia/Yangon",
    /** UTC+07:00 */
    AsiaBangkok = "Asia/Bangkok",
    /** UTC+08:00 */
    AsiaShanghai = "Asia/Shanghai",
    /** UTC+08:45 */
    AustraliaEucla = "Australia/Eucla",
    /** UTC+09:00 */
    AsiaTokyo = "Asia/Tokyo",
    /** UTC+09:30 */
    AustraliaAdelaide = "Australia/Adelaide",
    /** UTC+10:00 */
    AustraliaSydney = "Australia/Sydney",
    /** UTC+10:30 */
    AustraliaLordHowe = "Australia/Lord_Howe",
    /** UTC+11:00 */
    PacificPortMoresby = "Pacific/Port_Moresby",
    /** UTC+12:00 */
    PacificAuckland = "Pacific/Auckland",
    /** UTC+12:45 */
    PacificChatham = "Pacific/Chatham",
    /** UTC+13:00 */
    PacificTongatapu = "Pacific/Tongatapu",
    /** UTC+14:00 */
    PacificKiritimati = "Pacific/Kiritimati"
}
export type ReadRequest = {
    type: "GetVersion";
    params: GetVersion;
} | {
    type: "GetCoreInfo";
    params: GetCoreInfo;
} | {
    type: "ListGitProvidersFromConfig";
    params: ListGitProvidersFromConfig;
} | {
    type: "ListImageRegistriesFromConfig";
    params: ListImageRegistriesFromConfig;
} | {
    type: "GetServersSummary";
    params: GetServersSummary;
} | {
    type: "GetServer";
    params: GetServer;
} | {
    type: "GetServerState";
    params: GetServerState;
} | {
    type: "GetPeripheryInformation";
    params: GetPeripheryInformation;
} | {
    type: "GetServerActionState";
    params: GetServerActionState;
} | {
    type: "ListServers";
    params: ListServers;
} | {
    type: "ListFullServers";
    params: ListFullServers;
} | {
    type: "GetContainersSummary";
    params: GetContainersSummary;
} | {
    type: "ListAllContainers";
    params: ListAllContainers;
} | {
    type: "ListContainers";
    params: ListContainers;
} | {
    type: "GetResourceMatchingContainer";
    params: GetResourceMatchingContainer;
} | {
    type: "GetContainerLog";
    params: GetContainerLog;
} | {
    type: "SearchContainerLog";
    params: SearchContainerLog;
} | {
    type: "GetSystemInformation";
    params: GetSystemInformation;
} | {
    type: "GetSystemStats";
    params: GetSystemStats;
} | {
    type: "GetHistoricalServerStats";
    params: GetHistoricalServerStats;
} | {
    type: "ListSystemProcesses";
    params: ListSystemProcesses;
} | {
    type: "GetStacksSummary";
    params: GetStacksSummary;
} | {
    type: "GetStack";
    params: GetStack;
} | {
    type: "GetStackActionState";
    params: GetStackActionState;
} | {
    type: "GetStackLog";
    params: GetStackLog;
} | {
    type: "ListStackBuildImages";
    params: ListStackBuildImages;
} | {
    type: "SearchStackLog";
    params: SearchStackLog;
} | {
    type: "ListStacks";
    params: ListStacks;
} | {
    type: "ListFullStacks";
    params: ListFullStacks;
} | {
    type: "ListStackServices";
    params: ListStackServices;
} | {
    type: "ListAllStackServices";
    params: ListAllStackServices;
} | {
    type: "GetHistoricalStackStats";
    params: GetHistoricalStackStats;
} | {
    type: "GetReposSummary";
    params: GetReposSummary;
} | {
    type: "GetRepo";
    params: GetRepo;
} | {
    type: "GetRepoActionState";
    params: GetRepoActionState;
} | {
    type: "ListRepos";
    params: ListRepos;
} | {
    type: "ListFullRepos";
    params: ListFullRepos;
} | {
    type: "GetProceduresSummary";
    params: GetProceduresSummary;
} | {
    type: "GetProcedure";
    params: GetProcedure;
} | {
    type: "GetProcedureActionState";
    params: GetProcedureActionState;
} | {
    type: "ListProcedures";
    params: ListProcedures;
} | {
    type: "ListFullProcedures";
    params: ListFullProcedures;
} | {
    type: "GetActionsSummary";
    params: GetActionsSummary;
} | {
    type: "GetAction";
    params: GetAction;
} | {
    type: "GetActionActionState";
    params: GetActionActionState;
} | {
    type: "ListActions";
    params: ListActions;
} | {
    type: "ListFullActions";
    params: ListFullActions;
} | {
    type: "ListSchedules";
    params: ListSchedules;
} | {
    type: "GetResourceSyncsSummary";
    params: GetResourceSyncsSummary;
} | {
    type: "GetResourceSync";
    params: GetResourceSync;
} | {
    type: "GetResourceSyncActionState";
    params: GetResourceSyncActionState;
} | {
    type: "ListResourceSyncs";
    params: ListResourceSyncs;
} | {
    type: "ListFullResourceSyncs";
    params: ListFullResourceSyncs;
} | {
    type: "GetAlertersSummary";
    params: GetAlertersSummary;
} | {
    type: "GetAlerter";
    params: GetAlerter;
} | {
    type: "ListAlerters";
    params: ListAlerters;
} | {
    type: "ListFullAlerters";
    params: ListFullAlerters;
} | {
    type: "ExportAllResourcesToToml";
    params: ExportAllResourcesToToml;
} | {
    type: "ExportResourcesToToml";
    params: ExportResourcesToToml;
} | {
    type: "GetTag";
    params: GetTag;
} | {
    type: "ListTags";
    params: ListTags;
} | {
    type: "GetUsername";
    params: GetUsername;
} | {
    type: "GetPermission";
    params: GetPermission;
} | {
    type: "FindUser";
    params: FindUser;
} | {
    type: "ListUsers";
    params: ListUsers;
} | {
    type: "ListApiKeys";
    params: ListApiKeys;
} | {
    type: "ListApiKeysForServiceUser";
    params: ListApiKeysForServiceUser;
} | {
    type: "ListPermissions";
    params: ListPermissions;
} | {
    type: "ListUserTargetPermissions";
    params: ListUserTargetPermissions;
} | {
    type: "GetUserGroup";
    params: GetUserGroup;
} | {
    type: "ListUserGroups";
    params: ListUserGroups;
} | {
    type: "GetUpdate";
    params: GetUpdate;
} | {
    type: "ListUpdates";
    params: ListUpdates;
} | {
    type: "ListAlerts";
    params: ListAlerts;
} | {
    type: "GetAlert";
    params: GetAlert;
} | {
    type: "GetGitProviderAccount";
    params: GetGitProviderAccount;
} | {
    type: "ListGitProviderAccounts";
    params: ListGitProviderAccounts;
} | {
    type: "GetImageRegistryAccount";
    params: GetImageRegistryAccount;
} | {
    type: "ListImageRegistryAccounts";
    params: ListImageRegistryAccounts;
} | {
    type: "ListOnboardingKeys";
    params: ListOnboardingKeys;
};
export declare enum RepoWebhookAction {
    Clone = "Clone",
    Pull = "Pull",
    Build = "Build"
}
/** The specific types of permission that a User or UserGroup can have on a resource. */
export declare enum SpecificPermission {
    /**
     * On **Server**
     * - Allowed to attach Stacks, Deployments, Repos, Builders to the Server
     * On **Builder**
     * - Allowed to attach Builds to the Builder
     * On **Build**
     * - Allowed to attach Deployments to the Build
     */
    Attach = "Attach",
    /**
     * On **Server**
     * - Access the `container inspect` apis
     * On **Stack / Deployment**
     * - Access `container inspect` apis for associated containers
     */
    Inspect = "Inspect",
    /**
     * On **Server**
     * - Read all container logs on the server
     * On **Stack / Deployment**
     * - Read the container logs
     */
    Logs = "Logs",
    /**
     * On **Server**
     * - Read all the processes on the host
     */
    Processes = "Processes"
}
export declare enum StackWebhookAction {
    Refresh = "Refresh",
    Deploy = "Deploy"
}
export declare enum SyncWebhookAction {
    Refresh = "Refresh",
    Sync = "Sync"
}
export declare enum TerminationSignal {
    SigHup = "SIGHUP",
    SigInt = "SIGINT",
    SigQuit = "SIGQUIT",
    SigTerm = "SIGTERM"
}
export type WriteRequest = {
    type: "UpdateResourceMeta";
    params: UpdateResourceMeta;
} | {
    type: "CreateServer";
    params: CreateServer;
} | {
    type: "CopyServer";
    params: CopyServer;
} | {
    type: "DeleteServer";
    params: DeleteServer;
} | {
    type: "UpdateServer";
    params: UpdateServer;
} | {
    type: "RenameServer";
    params: RenameServer;
} | {
    type: "UpdateServerPublicKey";
    params: UpdateServerPublicKey;
} | {
    type: "RotateServerKeys";
    params: RotateServerKeys;
} | {
    type: "CreateStack";
    params: CreateStack;
} | {
    type: "CopyStack";
    params: CopyStack;
} | {
    type: "DeleteStack";
    params: DeleteStack;
} | {
    type: "UpdateStack";
    params: UpdateStack;
} | {
    type: "RenameStack";
    params: RenameStack;
} | {
    type: "RefreshStackCache";
    params: RefreshStackCache;
} | {
    type: "CreateRepo";
    params: CreateRepo;
} | {
    type: "CopyRepo";
    params: CopyRepo;
} | {
    type: "DeleteRepo";
    params: DeleteRepo;
} | {
    type: "UpdateRepo";
    params: UpdateRepo;
} | {
    type: "RenameRepo";
    params: RenameRepo;
} | {
    type: "RefreshRepoCache";
    params: RefreshRepoCache;
} | {
    type: "CreateProcedure";
    params: CreateProcedure;
} | {
    type: "CopyProcedure";
    params: CopyProcedure;
} | {
    type: "DeleteProcedure";
    params: DeleteProcedure;
} | {
    type: "UpdateProcedure";
    params: UpdateProcedure;
} | {
    type: "RenameProcedure";
    params: RenameProcedure;
} | {
    type: "CreateAction";
    params: CreateAction;
} | {
    type: "CopyAction";
    params: CopyAction;
} | {
    type: "DeleteAction";
    params: DeleteAction;
} | {
    type: "UpdateAction";
    params: UpdateAction;
} | {
    type: "RenameAction";
    params: RenameAction;
} | {
    type: "CreateResourceSync";
    params: CreateResourceSync;
} | {
    type: "CopyResourceSync";
    params: CopyResourceSync;
} | {
    type: "DeleteResourceSync";
    params: DeleteResourceSync;
} | {
    type: "UpdateResourceSync";
    params: UpdateResourceSync;
} | {
    type: "RenameResourceSync";
    params: RenameResourceSync;
} | {
    type: "WriteSyncFileContents";
    params: WriteSyncFileContents;
} | {
    type: "CommitSync";
    params: CommitSync;
} | {
    type: "RefreshResourceSyncPending";
    params: RefreshResourceSyncPending;
} | {
    type: "CreateAlerter";
    params: CreateAlerter;
} | {
    type: "CopyAlerter";
    params: CopyAlerter;
} | {
    type: "DeleteAlerter";
    params: DeleteAlerter;
} | {
    type: "UpdateAlerter";
    params: UpdateAlerter;
} | {
    type: "RenameAlerter";
    params: RenameAlerter;
} | {
    type: "CreateOnboardingKey";
    params: CreateOnboardingKey;
} | {
    type: "UpdateOnboardingKey";
    params: UpdateOnboardingKey;
} | {
    type: "DeleteOnboardingKey";
    params: DeleteOnboardingKey;
} | {
    type: "PushRecentlyViewed";
    params: PushRecentlyViewed;
} | {
    type: "SetLastSeenUpdate";
    params: SetLastSeenUpdate;
} | {
    type: "CreateLocalUser";
    params: CreateLocalUser;
} | {
    type: "DeleteUser";
    params: DeleteUser;
} | {
    type: "CreateServiceUser";
    params: CreateServiceUser;
} | {
    type: "UpdateServiceUserDescription";
    params: UpdateServiceUserDescription;
} | {
    type: "CreateApiKeyForServiceUser";
    params: CreateApiKeyForServiceUser;
} | {
    type: "DeleteApiKeyForServiceUser";
    params: DeleteApiKeyForServiceUser;
} | {
    type: "CreateUserGroup";
    params: CreateUserGroup;
} | {
    type: "RenameUserGroup";
    params: RenameUserGroup;
} | {
    type: "DeleteUserGroup";
    params: DeleteUserGroup;
} | {
    type: "AddUserToUserGroup";
    params: AddUserToUserGroup;
} | {
    type: "RemoveUserFromUserGroup";
    params: RemoveUserFromUserGroup;
} | {
    type: "SetUsersInUserGroup";
    params: SetUsersInUserGroup;
} | {
    type: "SetEveryoneUserGroup";
    params: SetEveryoneUserGroup;
} | {
    type: "UpdateUserAdmin";
    params: UpdateUserAdmin;
} | {
    type: "UpdateUserBasePermissions";
    params: UpdateUserBasePermissions;
} | {
    type: "UpdatePermissionOnResourceType";
    params: UpdatePermissionOnResourceType;
} | {
    type: "UpdatePermissionOnTarget";
    params: UpdatePermissionOnTarget;
} | {
    type: "CreateTag";
    params: CreateTag;
} | {
    type: "DeleteTag";
    params: DeleteTag;
} | {
    type: "RenameTag";
    params: RenameTag;
} | {
    type: "UpdateTagColor";
    params: UpdateTagColor;
} | {
    type: "CreateGitProviderAccount";
    params: CreateGitProviderAccount;
} | {
    type: "UpdateGitProviderAccount";
    params: UpdateGitProviderAccount;
} | {
    type: "DeleteGitProviderAccount";
    params: DeleteGitProviderAccount;
} | {
    type: "CreateImageRegistryAccount";
    params: CreateImageRegistryAccount;
} | {
    type: "UpdateImageRegistryAccount";
    params: UpdateImageRegistryAccount;
} | {
    type: "DeleteImageRegistryAccount";
    params: DeleteImageRegistryAccount;
} | {
    type: "CloseAlert";
    params: CloseAlert;
};
export type WsLoginMessage = {
    type: "Jwt";
    params: {
        jwt: string;
    };
} | {
    type: "ApiKeys";
    params: {
        key: string;
        secret: string;
    };
};
