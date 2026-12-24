export type FileClassification = 'NEW' | 'MISMATCH' | 'VERIFIED_IGNORED' | 'SKIPPED' | 'ERROR';

export type TabType = 'pending' | 'new' | 'mismatch' | 'errors' | 'skiplist' | 'all';

export type DeviceCategory =
  | 'iphone'
  | 'apple_device'
  | 'portable_device'
  | 'mass_storage';

export interface DeviceInfo {
  id: string;
  name: string;
  manufacturer: string;
  description: string;
  model: string;
  protocol: string;
  device_type?: number | null;
  category: DeviceCategory;
  is_iphone: boolean;
  is_mass_storage: boolean;
}

export interface ScannedFile {
  object_id: string;
  relative_path: string;
  filename: string;
  size: number;
  status: FileClassification;
  target_relative_path: string;
  existing_size?: number | null;
  error?: string;
}

export interface ScanSummary {
  total_iphone_files: number;
  total_backup_files: number;
  new_count: number;
  mismatch_count: number;
  verified_ignored_count: number;
  skipped_count: number;
  error_count?: number;
}

export interface ScanProgressPayload {
  stage:
    | 'connecting'
    | 'enumerating'
    | 'indexing'
    | 'classifying'
    | 'completed'
    | 'incomplete'
    | 'cancelled';
  message: string;
  current: number;
  total: number;
  percent: number;
}

export interface ScanResult {
  files: ScannedFile[];
  summary: ScanSummary;
  skip_list: string[];
  /** Paths of incomplete transfers cleaned up on startup (crash recovery); will be re-synced. */
  recovered_files: string[];
  backup_dir_exists?: boolean;
  backup_read_errors?: number;
  folders_scanned?: number;
  dcim_subfolders?: number;
  scan_warnings?: string[];
  is_partial_scan?: boolean;
  previous_scan_files?: number | null;
  previous_scan_folders?: number | null;
}

export type ScanCheckpointStage = 'in_progress' | 'device_scan_complete';

export interface ScanCheckpointInfo {
  device_id: string;
  device_name: string;
  backup_dir: string;
  stage: ScanCheckpointStage;
  files_count: number;
  folders_scanned: number;
  pending_folders_count: number;
  updated_at: number;
}

export interface CheckpointBannerState {
  message: string;
  hint: string | null;
  actionLabel: string;
  canResume: boolean;
  variant: 'info' | 'warning';
}

export interface PartialScanWarningState {
  deviceId: string;
  deviceName: string;
  message: string;
  filesCount: number;
  foldersScanned: number;
  dcimSubfolders: number;
  recoveredFilesCount: number;
}

export interface SyncProgressPayload {
  current_file_index: number;
  total_files: number;
  filename: string;
  relative_path: string;
  bytes_copied: number;
  total_bytes: number;
  status: 'copying' | 'completed' | 'skipped' | 'error' | 'aborted' | 'finished';
  speed_bytes_sec: number;
  error?: string;
}
