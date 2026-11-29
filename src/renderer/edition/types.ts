export interface ConfigSyncTargets {
  readonly claude: boolean;
  readonly codex: boolean;
  readonly antigravity?: boolean;
}

export interface ConfigSyncProgress {
  readonly progressId: string;
  readonly profileId: string;
  readonly phase: 'planning' | 'writing' | 'checking' | 'done' | 'failed';
  readonly completed: number;
  readonly total: number;
  readonly entries?: Readonly<Record<string, 'processing' | 'processed' | 'failed'>>;
}

export interface ConfigSyncProfile {
  readonly id: string;
  readonly name: string;
  readonly sources: readonly string[];
  readonly target: string;
  readonly targets: ConfigSyncTargets;
}

export type ConfigSyncReasoningEffort = 'low' | 'medium' | 'high' | 'xhigh';

export interface ConfigSyncModelRule {
  readonly source: string;
  readonly target: string;
}

export interface ConfigSyncModelMapping {
  readonly defaultReasoningEffort: ConfigSyncReasoningEffort;
  readonly rules: readonly ConfigSyncModelRule[];
}

export interface ConfigSyncProfilesConfig {
  readonly version: 5;
  readonly activeProfileId: string;
  readonly profiles: readonly ConfigSyncProfile[];
  /** Missing means enabled. */
  readonly autoSync?: boolean;
  /** Present only after the user edits the mapping; otherwise the shipped defaults apply. */
  readonly modelMapping?: ConfigSyncModelMapping;
  /** Read-only shipped defaults returned by the backend. */
  readonly defaultModelMapping?: ConfigSyncModelMapping;
}

export type ConfigSyncAutoEvent =
  | { readonly profileId: string; readonly result: ConfigSyncRunResult; readonly error?: undefined }
  | { readonly profileId: string; readonly error: string; readonly result?: undefined };

export interface ConfigSyncPreviewEntry {
  readonly kind: 'add' | 'update' | 'remove' | 'adopt' | 'blocked';
  readonly resource: string;
  readonly relativePath: string;
  readonly detail?: string;
  readonly warnings?: readonly string[];
  readonly reasonCode?: ConfigSyncIssueCode;
  readonly sourcePath?: string;
  readonly targetPath?: string;
  /** A target object will be preserved automatically before writing a file. */
  readonly resolvable?: boolean;
}

export type ConfigSyncIssueCode =
  | 'unsafe-path'
  | 'non-regular-target'
  | 'invalid-source'
  | 'ambiguous-output'
  | 'read-only'
  | 'file-busy'
  | 'permission-denied'
  | 'concurrent-change'
  | 'write-failed'
  | 'remove-failed';

export interface ConfigSyncIssue {
  readonly code: ConfigSyncIssueCode;
  readonly resource: string;
  readonly relativePath: string;
  readonly message: string;
  readonly sourcePath?: string;
  readonly targetPath?: string;
}

export interface ConfigSyncPreview {
  readonly profileId: string;
  readonly add: number;
  readonly update: number;
  readonly remove: number;
  readonly adopt: number;
  readonly unchanged: number;
  readonly skipped: number;
  readonly blocked: number;
  /** Target-content conflicts; included in automatic handling only after explicit arming. */
  readonly conflicts: number;
  /** Target-side conflicts that one-click automatic handling can safely preserve and resolve. */
  readonly resolvable: number;
  readonly warnings: number;
  readonly warningDetails?: readonly { readonly relativePath: string; readonly messages: readonly string[] }[];
  readonly warningsTruncated?: boolean;
  readonly entries: readonly ConfigSyncPreviewEntry[];
  readonly truncated: boolean;
  readonly ready: boolean;
  readonly message?: string;
  readonly sourceSummaries?: readonly ConfigSyncSourceSummary[];
}

export type ConfigSyncSourceKind = 'claude' | 'codex' | 'antigravity' | 'portable' | 'mixed' | 'unknown';

export interface ConfigSyncSourceCounts {
  readonly instructions: number;
  readonly skills: number;
  readonly agents: number;
}

export interface ConfigSyncSourceSummary {
  readonly sourceIndex: number;
  readonly path: string;
  readonly kind: ConfigSyncSourceKind;
  readonly claude: ConfigSyncSourceCounts;
  readonly codex: ConfigSyncSourceCounts;
  readonly antigravity?: ConfigSyncSourceCounts;
  readonly portable: ConfigSyncSourceCounts;
}

export interface ConfigSyncRunResult {
  readonly status: 'completed' | 'partial' | 'failed';
  readonly written: number;
  readonly removed: number;
  readonly forgotten?: number;
  readonly adopted: number;
  readonly failed: number;
  readonly completed: number;
  readonly issues: readonly ConfigSyncIssue[];
  readonly preview: ConfigSyncPreview;
}

export interface ExcelMarkdownResult {
  readonly canceled: boolean;
  readonly inputPath?: string;
  readonly outputPath?: string;
  readonly sheets?: number;
  readonly rows?: number;
  readonly images?: number;
  readonly files?: number;
  readonly succeeded?: number;
  readonly failed?: number;
  readonly vlmEnabled?: boolean;
  readonly results?: readonly ExcelMarkdownFileResult[];
}

export interface ExcelMarkdownFileResult {
  readonly inputPath: string;
  readonly outputPath?: string;
  readonly ok: boolean;
  readonly error?: string;
  readonly sheets?: number;
  readonly rows?: number;
  readonly images?: number;
  readonly warnings?: readonly string[];
}

export interface ExcelMarkdownBatchProgress {
  readonly jobId?: string;
  readonly fileIndex: number;
  readonly filePath?: string;
  readonly event: {
    readonly phase?: 'parsing' | 'extracting' | 'vlm' | 'assembling' | 'done' | string;
    readonly imgIndex?: number;
    readonly imgTotal?: number;
    readonly type?: string;
    readonly loaded?: number;
    readonly total?: number;
    readonly percent?: number;
    readonly message?: string;
  };
}

export interface ConfigSyncWorkspaceSuggestion {
  readonly workspaceRoot?: string;
  readonly clientRoot?: string;
  readonly primarySource?: string;
}
export interface EditionApi {
getSyncConfig(): Promise<ConfigSyncProfilesConfig>;
saveSyncConfig(payload: unknown): Promise<ConfigSyncProfilesConfig>;
previewConfigSync(payload: unknown): Promise<ConfigSyncPreview>;
runConfigSync(payload: unknown): Promise<ConfigSyncRunResult>;
getConfigSyncProgress?(): Promise<ConfigSyncProgress | null>;
onConfigSyncAuto?(listener: (event: ConfigSyncAutoEvent) => void): () => void;
openConfigSyncPath(payload: { profileId: string; filePath: string }): Promise<void>;
discoverConfigSyncWorkspace(payload: { selectedPath: string }): Promise<ConfigSyncWorkspaceSuggestion | undefined>;
convertExcelToMarkdown(): Promise<ExcelMarkdownResult>;
deviceConsole(action: string, data?: Record<string, unknown>): Promise<unknown>;
onDeviceConsole?(listener: (event: Record<string, unknown>) => void): () => void;
chooseExcelFiles(): Promise<readonly string[]>;
getPathForFile(file: File): string;
convertExcelFiles(payload: { providerId?: string | null; jobId: string; paths: readonly string[]; vlmEnabled: boolean; modelId?: string }): Promise<ExcelMarkdownResult>;
cancelExcelConversion(jobId: string): Promise<void>;
openExcelOutput(filePath: string): Promise<void>;
readExcelOutput(filePath: string): Promise<string>;
onExcelProgress(listener: (progress: ExcelMarkdownBatchProgress) => void): () => void;
}
