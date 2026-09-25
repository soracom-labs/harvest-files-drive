[English](README_en.md) | [日本語](README.md)

# SORACOM Harvest Files Drive for Windows

A desktop application that allows you to easily handle SORACOM Harvest Files from Windows Explorer just like a USB flash drive or an external drive (e.g., `S:` drive).

No need to memorize special commands—simply drag and drop files in Explorer to intuitively view, download, and upload data stored in Harvest Files.

---

## Key Features

- **Full Windows Explorer Integration**:
  - Mounted as a drive letter (e.g., `S:`), allowing you to browse, create, overwrite, rename, move, and delete files just like regular folders.
- **Safe "Read-Only" Default Design**:
  - Uploading and storing data in SORACOM Harvest Files incurs cloud usage fees, so it is mounted as **"Read-Only" by default for safety**.
  - Prevents unintended file placement, overwriting, and unexpected charges. You can easily switch to "Read/Write" mode in the settings screen whenever you need to write files.
- **Automatic Billing Monitoring, Notifications & Limit Protection (Auto Read-Only)**:
  - Periodically retrieves the current month's Harvest Files usage fees (storage fees and data retrieval fees), allowing you to check them at a glance from the system tray menu.
  - Notifies you via system tray notifications when usage fees increase.
  - Includes a safety feature that automatically switches the drive to "Read-Only" once charges exceed a preset limit (e.g., 1,000 JPY or $10.00 USD), preventing further cloud costs.
- **Intuitive GUI Settings**:
  - Easily configure drive letter assignment, SORACOM credentials, coverage type, access mode (RO/RW), billing notification settings, and more through an intuitive UI.
- **System Tray Resident & Windows Autostart**:
  - Runs quietly in the system tray after launch. Automatic startup on Windows login can be configured with a single click.

---

## Prerequisites

1. **Windows 10 or Windows 11 (64-bit)**
2. **SORACOM Account Credentials**:
   - A SAM user's "Auth Key ID" and "Auth Key Secret" (recommended)
   - Or, a "SORACOM CLI profile" already configured on your PC
   > **Note**: To use the automatic billing monitoring feature, the SAM user's permission policy must include `Billing:getBillingSummaryOfBillItems`.
3. **WinFsp (Windows File System Proxy)**:
   - An open-source driver required to run virtual drives on Windows.
   - The installer automatically detects WinFsp, but it is recommended to install it beforehand using one of the following methods:
     - **Install via winget**:
       ```powershell
       winget install WinFsp.WinFsp
       ```
     - **Download from the official website**:
       Download and run the latest installer from the [official WinFsp website (winfsp.dev)](https://winfsp.dev/).

---

## Installation

1. Download the latest installer (`harvest-files-drive-setup-<version>.exe`) from the [Releases page](https://github.com/soracom-labs/harvest-files-drive/releases).
2. Double-click the downloaded executable to start setup.
   > **Note (If Windows SmartScreen appears)**:
   > A "Windows protected your PC" screen may appear. Click **"More info"** and then select **"Run anyway"** to proceed.
3. Follow the on-screen instructions:
   - **WinFsp Check**: If WinFsp is not installed, a guidance dialog will appear.
   - **Select Shortcuts**: Choose whether to create shortcuts on the Desktop and/or Start Menu.
   - **Launch on Windows Startup**: Check this option if you want the app to automatically start and reside in the system tray when logging in.
4. Click "Finish" on the completion screen. The app will launch in the system tray and open the Settings window.

---

## Quick Start Guide (GUI)

### 1. Open the Settings Window

Upon installation completion, or by right-clicking the icon in the system tray (inside the "^" overflow area in the taskbar) and selecting **"⚙ Settings..."** (or open "SORACOM Harvest Files Drive Settings" from the Start Menu).

### 2. Add and Configure a Drive

In the Settings window ("⚙ SORACOM Harvest Files Drive Settings"), click **"＋ Add Drive"** and configure the required fields:

| Setting Item | Description | Example |
| :--- | :--- | :--- |
| **Config Name (Name)** | Identifier for this drive configuration | `my-harvest` |
| **Drive Letter** | Drive letter to assign in Windows Explorer | `S:` |
| **Coverage** | Japan Coverage (`jp`) or Global Coverage (`g`) | `jp` |
| **Root Path** | Root folder path on Harvest Files to mount | `/` (entire repository) or `/users/alice` |
| **Access Mode** | **"Read-Only" by default for safety**.<br>Select "Read/Write" if you need to add, edit, or delete files. | Read-Only (RO) |
| **Auth Method** | Select direct **AuthKey input** for SAM user, or **SORACOM CLI profile** | AuthKey |
| **AuthKey ID / Secret** | SAM user API credentials generated in SORACOM User Console | `key-...` / `secret-...` |
| **Billing Notifications** | (Optional) Whether to receive system tray notifications on cost changes | Enabled (checked) |
| **Notification Threshold** | (Optional) Minimum cost change threshold to trigger a notification (in currency units) | `100` (or `1.0` for USD, etc.) |
| **Auto RO Threshold** | (Optional) Maximum billing amount to trigger automatic switch to Read-Only mode (0 to disable) | `1000` (or `10.0` for USD, etc.) |

Click **"💾 Save and Apply Settings"** at the bottom to save and apply your configuration immediately.

### 3. Use Files in Explorer

Once configured, the new drive (e.g., `S:`) appears in Windows Explorer (under "This PC").

- **Download Files**:
  Drag and drop files from the drive to your desktop or a local folder to copy them.
- **View Files**:
  Double-click text files, images, etc., to open them directly as usual.
- **Upload / Edit / Delete Files**:
  When the access mode is set to "Read/Write", you can drag and drop local files into the drive, rename them, or delete them.
  > **Note**: In "Read-Only" mode, attempts to create, modify, or delete files will be blocked by Windows with a "The disk is write-protected" message, preventing accidental modifications.

### 4. System Tray Menu Features

Right-click the icon in the notification area (system tray) at the bottom right of the taskbar to access the following features:

- **`📂 Open: S: [RO] (Drive Name)`**:
  Opens the target drive in Windows Explorer with one click.
- **`💰 Month's Cost: ¥220 (Storage: ¥200, Retrieval: ¥20)`**:
  Displays the current month's cumulative Harvest Files costs in real time.
- **`⚙ Settings...`**:
  Opens the GUI settings window to add/modify drives and billing notification settings.
- **`📁 Open Config Folder` / `📄 Open Logs Folder`**:
  Directly opens the configuration and log directory for troubleshooting.
- **`✓ Run on Windows Startup`**:
  Toggles whether to start automatically when Windows boots by simply clicking the check item.
- **`✖ Unmount and Exit`**:
  Safely unmounts all virtual drives and terminates the application.

---

## Important Notes

### 1. SORACOM Harvest Files Pricing
Since SORACOM Harvest Files is a cloud object storage service, cloud usage fees are incurred based on the volume of uploaded (stored) and downloaded (retrieved) data (approximate baseline: 200 JPY/GB for storage, 20 JPY/GB for retrieval, excluding tax; check official SORACOM pricing for regional/currency details).
- To prevent unintended upload charges, we recommend keeping the drive in **"Read-Only"** mode when writing is not needed.
- Setting the Auto RO billing limit ensures that even if a large amount of data is written inadvertently, the drive will automatically switch to read-only mode upon reaching the threshold.

### 2. File Naming Differences Between Windows and Harvest Files
There are differences in supported filename characters between Harvest Files (cloud) and Windows:
- **Characters not allowed in Windows**:
  Characters such as `\`, `:`, `*`, `?`, `"`, `<`, `>`, and `|` cannot be used in Windows filenames. If files containing these characters are uploaded from other environments (e.g., Linux or via API), errors may occur when accessing them in Windows Explorer.
- **Trailing spaces and dots**:
  Filenames ending with spaces or trailing periods (`.`) are not properly handled by Windows.
- **Recommended Naming Conventions**:
  We recommend using standard characters such as alphanumeric characters, hyphens (`-`), underscores (`_`), and standard UTF-8 characters.

### 3. Explorer Free Space Display
Windows Explorer displays the free space of the drive as **"1.00 TB free"**.
While SORACOM Harvest Files can store data in the cloud without a strict local disk capacity limit, a virtual free space value (1.00 TB) is reported to prevent Windows from misidentifying the drive as full and blocking writes. This does not reflect actual remaining cloud storage or billing quotas.

---

## Advanced Features

Information for advanced users who prefer operating drives directly from Command Prompt / PowerShell / batch files, or editing configuration files in a text editor.

### Command Line Interface (CLI)

```powershell
# Mount all configured drives and run in foreground (Ctrl+C to exit)
harvest-files-drive.exe mount

# Mount a specific drive letter only
harvest-files-drive.exe mount --drive S

# Run in system tray resident mode
harvest-files-drive.exe tray

# Open the GUI settings window directly
harvest-files-drive.exe config gui

# Add a drive using the interactive CLI wizard
harvest-files-drive.exe config add

# List registered drive configurations
harvest-files-drive.exe config list

# Enable / check status / disable Windows autostart
harvest-files-drive.exe autostart enable
harvest-files-drive.exe autostart status
harvest-files-drive.exe autostart disable
```

### Direct Configuration Editing (`config.toml`)

The configuration file is stored at `%APPDATA%\harvest-files-drive\config.toml`. You can edit it directly with a text editor:

```toml
# Metadata cache time-to-live in seconds
metadata_cache_ttl_secs = 10

# Global billing monitoring settings
[billing]
check_interval_mins = 10       # Billing check interval in minutes (minimum 5 minutes)

# Drive 1: Japan Coverage (JPY) / Read-Only drive (safe default setting)
[[drives]]
name = "alice-personal"
drive_letter = "S"
coverage = "jp"
root_path = "/users/alice"
read_only = true               # Defaults to true when omitted
auth_key_id = "key-xxxxxxxxxxxx"
auth_key = "secret-xxxxxxxxxxxx"
volume_label = "Harvest-Alice"
enable_notification = true     # System tray notification on price changes
notification_threshold = 100.0 # Notification threshold in currency units (JPY)
auto_ro_threshold = 1000.0     # Auto-RO cutoff threshold (JPY, 0 or unset to disable)

# Drive 2: Global Coverage (USD) / Writable drive (Read/Write)
[[drives]]
name = "shared-iot"
drive_letter = "T"
coverage = "g"
root_path = "/"
read_only = false              # Explicitly set to false to allow write operations
soracom_profile = "default"    # Use SORACOM CLI profile
volume_label = "Harvest-Shared"
enable_notification = true
notification_threshold = 1.0   # Notification threshold in currency units (USD)
auto_ro_threshold = 20.0       # Auto-RO cutoff threshold (USD)
```

---

## Developers

For instructions on building from source code, running tests, packaging the NSIS installer, and details on internal architecture and design specifications, please refer to [DEVELOPMENT.md](DEVELOPMENT.md).

---

## Disclaimer & Support Policy

- This software is provided as an open-source community project under `soracom-labs` on an "AS-IS" basis without warranties of any kind.
- It is not covered by official commercial technical support from Soracom, Inc. (SORACOM Support).
- Bug reports, feature requests, and feedback are welcome through GitHub [Issues](https://github.com/soracom-labs/harvest-files-drive/issues) or [Discussions](https://github.com/soracom-labs/harvest-files-drive/discussions).
- Please handle your data with care and maintain appropriate backups. We encourage utilizing the default Read-Only mode and automatic billing protection thresholds to prevent unintended modifications and unexpected cloud costs.

---

## License

[MIT License](LICENSE)

