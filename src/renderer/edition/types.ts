export interface ConfigSyncTargets {
  readonly claude: boolean;
  readonly codex: boolean;
  readonly antigravity?: boolean;
  readonly kiro?: boolean;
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

export type ConfigSyncReasoningEffort = 'low' | 'medium' | 'high' | 'xhigh' | 'max';

export interface ConfigSyncModelRule {
  readonly source: string;
  readonly target: string;
}

export interface ConfigSyncModelMapping {
  readonly defaultReasoningEffort: ConfigSyncReasoningEffort;
  readonly rules: readonly ConfigSyncModelRule[];
}

export interface ConfigSyncDefaultMappingMeta {
  readonly source: 'bundled';
}

export interface ConfigSyncProfilesConfig {
  readonly version: 5;
  readonly activeProfileId: string;
  readonly profiles: readonly ConfigSyncProfile[];
  /** Missing means enabled. */
  readonly autoSync?: boolean;
  /** Present only after the user edits the Claude mapping; otherwise defaults apply. */
  readonly claudeModelMapping?: readonly ConfigSyncModelRule[];
  /** Read-only bundled defaults for Claude. */
  readonly defaultClaudeModelMapping?: readonly ConfigSyncModelRule[];
  /** Present only after the user edits the Codex/ChatGPT mapping; otherwise the shipped defaults apply. */
  readonly modelMapping?: ConfigSyncModelMapping;
  /** Read-only shipped defaults for Codex/ChatGPT. */
  readonly defaultModelMapping?: ConfigSyncModelMapping;
  /** Present only after the user edits the Kiro mapping; otherwise defaults apply. */
  readonly kiroModelMapping?: readonly ConfigSyncModelRule[];
  /** Read-only bundled defaults for Kiro. */
  readonly defaultKiroModelMapping?: readonly ConfigSyncModelRule[];
  readonly defaultModelMappingMeta?: ConfigSyncDefaultMappingMeta;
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

export interface ConfigSyncDiffRequest {
  readonly profileId: string;
  readonly relativePath: string;
  readonly sourcePath?: string;
  readonly targetPath?: string;
  readonly kind?: ConfigSyncPreviewEntry['kind'];
  readonly version?: 5;
  readonly activeProfileId?: string;
  readonly profiles?: readonly ConfigSyncProfile[];
}

export interface ConfigSyncDiffResult {
  readonly relativePath: string;
  readonly kind: ConfigSyncPreviewEntry['kind'] | string;
  readonly sourceText?: string | null;
  readonly targetText?: string | null;
  readonly sourcePath?: string | null;
  readonly targetPath?: string | null;
  readonly binary?: boolean;
  readonly truncated?: boolean;
  readonly identical?: boolean;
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
  | 'parent-link'
  | 'write-failed'
  | 'remove-failed';

export interface ConfigSyncParentObstacle {
  readonly relativePath: string;
  readonly targetPath: string;
  readonly isLink: boolean;
  readonly linkTarget?: string | null;
}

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
  readonly parentObstacles?: readonly ConfigSyncParentObstacle[];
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

export interface HeroSmsConfig {
  readonly configured: boolean;
  readonly apiKey: string;
  readonly baseUrl: string;
  readonly defaultBaseUrl: string;
  readonly defaultMaxPrice: number | null;
  readonly recentServices: readonly string[];
}

export interface HeroSmsCountry {
  readonly id: number;
  readonly name: string;
  readonly eng: string;
  readonly chn: string;
  readonly rent: boolean;
  readonly retry: boolean;
  readonly multiService: boolean;
}

export interface HeroSmsService {
  readonly code: string;
  readonly name: string;
}

export interface HeroSmsCatalog {
  readonly countries: readonly HeroSmsCountry[];
  readonly services: readonly HeroSmsService[];
  readonly operatorsByCountry?: Readonly<Record<string, readonly string[]>>;
  readonly fetchedAt: number;
  readonly cached: boolean;
}

export interface HeroSmsPriceTier {
  readonly price: number;
  readonly priceRaw?: string;
  readonly count: number;
  readonly cumulativeCount?: number;
}

export interface HeroSmsOperatorDeliverability {
  readonly code: string;
  readonly rate: number;
  readonly share?: number | null;
}

export interface HeroSmsOperatorOffer {
  readonly code: string;
  readonly count: number;
  readonly defaultPriceCount?: number;
  readonly price: number | null;
  readonly retailPrice?: number | null;
  readonly rate?: number | null;
  readonly share?: number | null;
  readonly priceTiers?: readonly HeroSmsPriceTier[];
}

export interface HeroSmsActivationPrice {
  readonly countryId: number;
  readonly countryName: string;
  readonly countryEng: string;
  readonly price: number;
  readonly defaultPrice?: number | null;
  readonly retailPrice: number | null;
  readonly count: number;
  readonly physicalCount?: number | null;
  readonly defaultPriceCount?: number;
  readonly rank?: number;
  readonly popularRank?: number | null;
  readonly rate?: number | null;
  readonly operators?: readonly HeroSmsOperatorDeliverability[];
  readonly priceTiers?: readonly HeroSmsPriceTier[];
}

export type HeroSmsActivationState = 'waiting' | 'waiting_retry' | 'received' | 'finished' | 'canceled';

export interface HeroSmsActivationOrder {
  readonly id: string;
  readonly phone: string;
  readonly service: string;
  readonly serviceName: string;
  readonly countryId: number | null;
  readonly countryName: string;
  readonly cost: number | null;
  readonly operator: string | null;
  readonly canRetry: boolean;
  readonly status: HeroSmsActivationState;
  readonly code: string | null;
  readonly smsText: string | null;
  readonly smsTexts?: readonly string[];
  readonly codes: readonly string[];
  readonly createdAt: string;
  readonly receivedAt?: string | null;
  readonly expiresAt: string | null;
  readonly isMine?: boolean;
}

export interface HeroSmsPollResult {
  readonly id: string;
  readonly status: HeroSmsActivationState;
  readonly code: string | null;
  readonly codes?: readonly string[];
  readonly smsText: string | null;
  readonly dateTime: string | null;
  readonly raw: string;
}

export interface HeroSmsRentCountry {
  readonly id: number;
  readonly name: string;
  readonly eng: string;
}

export interface HeroSmsRentService {
  readonly code: string;
  readonly name: string;
  readonly cost: number;
  readonly retailCost: number | null;
  readonly quant: number;
}

export interface HeroSmsRentCatalog {
  readonly time: number;
  readonly selectedCountry: number | null;
  readonly countries: readonly HeroSmsRentCountry[];
  readonly operators: readonly string[];
  readonly services: readonly HeroSmsRentService[];
}

export interface HeroSmsRentOrder {
  readonly id: string;
  readonly phone: string;
  readonly service: string;
  readonly serviceName: string;
  readonly countryId: number | null;
  readonly countryName: string;
  readonly operator: string;
  readonly endDate: string;
  readonly cost?: number | null;
  readonly status: 'active' | 'finished' | 'canceled';
  readonly rentHours?: number | null;
  readonly createdAt?: string;
  readonly isMine?: boolean;
}

export interface HeroSmsRentMessage {
  readonly id: string;
  readonly phoneFrom: string;
  readonly service: string;
  readonly text: string;
  readonly date: string;
  readonly extractedCode: string | null;
}

export interface HeroSmsRentStatus {
  readonly id: string;
  readonly status: 'active' | 'finished' | 'canceled';
  readonly quantity: number;
  readonly messages: readonly HeroSmsRentMessage[];
}

export interface HeroSmsHistoryRecord {
  readonly id: string;
  readonly kind: 'activation' | 'rent';
  readonly phone: string;
  readonly service: string;
  readonly serviceName: string;
  readonly countryId: number | null;
  readonly countryName: string;
  readonly cost: number | null;
  readonly status: string;
  readonly code: string | null;
  readonly smsText: string | null;
  readonly codes: readonly string[];
  readonly createdAt: string;
  readonly updatedAt: string;
  readonly endDate: string | null;
  readonly operator: string | null;
  readonly rentHours: number | null;
  readonly isMine?: boolean;
}

export interface FeishuExportConfig {
  readonly version: number;
  readonly appId: string;
  readonly appSecret: string;
  readonly outputDir: string;
  readonly maxDepth: number;
  readonly includeWikiChildren: boolean;
  readonly compactSheet: boolean;
  readonly compactWhiteboard: boolean;
  readonly vlmMode: 'none' | 'whiteboards' | 'all';
}

export interface FeishuAuthStatus {
  readonly authorized: boolean;
  readonly canRefresh: boolean;
  readonly userName: string;
  readonly openId: string;
  readonly appId: string;
  readonly credentialSource: string;
  readonly expiresAt: number | null;
  readonly error: string | null;
  readonly toolInstalled?: boolean;
}

export interface FeishuExportProgress {
  readonly jobId: string;
  readonly sourceIndex: number;
  readonly phase: 'downloading' | 'exporting' | 'compacting' | 'vlm' | 'done' | 'error' | string;
  readonly message: string;
  readonly rootTitle?: string;
  readonly exportedDocs?: number;
  readonly imgIndex?: number;
  readonly imgTotal?: number;
  readonly downloadPercent?: number;
}

export interface FeishuPermissionWarning {
  readonly label: string;
  readonly url: string;
  readonly errorCode: number | null;
  readonly reason: string;
  readonly action: string;
}

export interface FeishuCompactionStats {
  readonly filesScanned: number;
  readonly tablesCompacted: number;
  readonly whiteboardsCompacted: number;
  readonly charsBefore: number;
  readonly charsAfter: number;
  readonly errors: readonly string[];
}

export interface FeishuVlmStats {
  readonly imagesFound: number;
  readonly imagesReplaced: number;
  readonly imagesFailed: number;
  readonly failures: readonly string[];
}

export interface FeishuExportSummary {
  readonly exportedDocs: number;
  readonly exportedSheets: number;
  readonly exportedBitables: number;
  readonly downloadedImages: number;
  readonly weakFallbackDocs: readonly string[];
  readonly permissionWarnings: readonly FeishuPermissionWarning[];
  readonly failedImageCount: number;
  readonly compaction: FeishuCompactionStats;
  readonly vlm: FeishuVlmStats;
}

export interface FeishuRootExportResult {
  readonly source: string;
  readonly title: string;
  readonly kind: string;
  readonly ok: boolean;
  readonly outputPath: string | null;
  readonly outputDir: string;
  readonly error: string | null;
  readonly summary: FeishuExportSummary;
}

export interface FeishuExportBatchResult {
  readonly jobId: string;
  readonly canceled: boolean;
  readonly total: number;
  readonly succeeded: number;
  readonly failed: number;
  readonly outputDir: string;
  readonly results: readonly FeishuRootExportResult[];
}

export interface FeishuDiagnoseItem {
  readonly source: string;
  readonly ok: boolean;
  readonly error?: string;
  readonly descriptor?: {
    readonly key: string;
    readonly kind: string;
    readonly token: string;
    readonly title: string;
    readonly hasChild?: boolean;
  };
}

export interface EditionApi {
  getSyncConfig(): Promise<ConfigSyncProfilesConfig>;
  saveSyncConfig(payload: unknown): Promise<ConfigSyncProfilesConfig>;
  previewConfigSync(payload: unknown): Promise<ConfigSyncPreview>;
  previewConfigSyncDiff?(payload: ConfigSyncDiffRequest): Promise<ConfigSyncDiffResult>;
  runConfigSync(payload: unknown): Promise<ConfigSyncRunResult>;
  getConfigSyncProgress?(): Promise<ConfigSyncProgress | null>;
  onConfigSyncAuto?(listener: (event: ConfigSyncAutoEvent) => void): () => void;
  openConfigSyncPath(payload: { profileId: string; filePath: string }): Promise<void>;
  discoverConfigSyncWorkspace(payload: { selectedPath: string }): Promise<ConfigSyncWorkspaceSuggestion | undefined>;
  convertExcelToMarkdown(): Promise<ExcelMarkdownResult>;
  deviceConsole(action: string, data?: Record<string, unknown>): Promise<unknown>;
  onDeviceConsole?(listener: (event: Record<string, unknown>) => void): () => void;
  feishuExport(action: string, data?: Record<string, unknown>): Promise<unknown>;
  onFeishuProgress?(listener: (event: FeishuExportProgress) => void): () => void;
  heroSms(action: string, data?: Record<string, unknown>): Promise<unknown>;
  chooseExcelFiles(): Promise<readonly string[]>;
  getPathForFile(file: File): string;
  convertExcelFiles(payload: { providerId?: string | null; jobId: string; paths: readonly string[]; outputDir?: string; vlmEnabled: boolean; modelId?: string }): Promise<ExcelMarkdownResult>;
  cancelExcelConversion(jobId: string): Promise<void>;
  openExcelOutput(filePath: string): Promise<void>;
  readExcelOutput(filePath: string): Promise<string>;
  onExcelProgress(listener: (progress: ExcelMarkdownBatchProgress) => void): () => void;
}
