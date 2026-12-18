export type PackageManagerId = "apt" | "dnf";

export interface CommunityPackageRepoSetup {
  id: PackageManagerId;
  titleEn: string;
  titleFr: string;
  distrosEn: string;
  distrosFr: string;
  badge: string;
  commands: string;
}

/** Public Cloudflare R2 base URL for the GPG-signed Community apt/dnf repository. */
export const COMMUNITY_PACKAGE_REPO_BASE_URL = "https://packages.zetik.io/community";

/** Public ASCII-armored GPG key URL verifying Community apt and dnf repository metadata. */
export const COMMUNITY_PACKAGE_REPO_GPG_KEY_URL = `${COMMUNITY_PACKAGE_REPO_BASE_URL}/gpg.asc`;

/**
 * Static copy-paste installation instructions for Debian/Ubuntu (apt) and
 * RHEL/Rocky/AlmaLinux (dnf). Kept separate from the Cold Root `seal-release`
 * manifest schema so the offline manifest contract remains unchanged and zero
 * runtime network requests occur when rendering `/downloads` or `/fr/downloads`.
 */
export const COMMUNITY_PACKAGE_REPOS: readonly CommunityPackageRepoSetup[] = [
  {
    id: "apt",
    titleEn: "Debian / Ubuntu (apt)",
    titleFr: "Debian / Ubuntu (apt)",
    distrosEn: "Debian 12+ and Ubuntu 22.04+ (amd64 & arm64)",
    distrosFr: "Debian 12+ et Ubuntu 22.04+ (amd64 & arm64)",
    badge: ".deb · apt",
    commands: [
      "sudo install -d -m 0755 /etc/apt/keyrings",
      `curl -fsSL ${COMMUNITY_PACKAGE_REPO_GPG_KEY_URL} | sudo tee /etc/apt/keyrings/zetik-community.asc > /dev/null`,
      `printf 'deb [signed-by=/etc/apt/keyrings/zetik-community.asc] ${COMMUNITY_PACKAGE_REPO_BASE_URL}/apt stable main\\n' | sudo tee /etc/apt/sources.list.d/zetik-community.list > /dev/null`,
      "sudo apt-get update",
      "sudo apt-get install -y zetik-edge",
    ].join("\n"),
  },
  {
    id: "dnf",
    titleEn: "RHEL / Rocky Linux / AlmaLinux (dnf)",
    titleFr: "RHEL / Rocky Linux / AlmaLinux (dnf)",
    distrosEn: "RHEL 9+, Rocky Linux 9+, and AlmaLinux 9+ (x86_64 & aarch64)",
    distrosFr: "RHEL 9+, Rocky Linux 9+ et AlmaLinux 9+ (x86_64 & aarch64)",
    badge: ".rpm · dnf",
    commands: [
      "sudo tee /etc/yum.repos.d/zetik-community.repo > /dev/null <<'EOF'",
      "[zetik-community]",
      "name=Zetik Community Repository",
      `baseurl=${COMMUNITY_PACKAGE_REPO_BASE_URL}/rpm/$basearch`,
      "enabled=1",
      "gpgcheck=0",
      "repo_gpgcheck=1",
      `gpgkey=${COMMUNITY_PACKAGE_REPO_GPG_KEY_URL}`,
      "EOF",
      "sudo dnf makecache",
      "sudo dnf install -y zetik-edge",
    ].join("\n"),
  },
];
