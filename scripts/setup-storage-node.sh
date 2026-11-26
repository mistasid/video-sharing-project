#!/usr/bin/env bash
#
# Provisions a standalone storage node for VideoShare's multi-server storage.
#
# Run this on a fresh Ubuntu/Debian VPS as root:
#   curl -fsSL https://your-domain/setup-storage-node.sh | bash
# or copy it over and run:
#   sudo bash setup-storage-node.sh
#
# It installs SeaweedFS (S3-compatible object storage), runs it as a
# systemd service with its own access key/secret, opens the firewall for
# the S3 port, and prints everything you need to paste into
# Admin -> Storage Servers -> Add Server on your VideoShare instance.
#
# Override any of these by exporting them before running the script, e.g.:
#   S3_PORT=9000 ACCESS_KEY=mykey SECRET_KEY=mysecret bash setup-storage-node.sh

set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
    echo "Please run this script as root (sudo bash setup-storage-node.sh)" >&2
    exit 1
fi

S3_PORT="${S3_PORT:-9000}"
BUCKET="${BUCKET:-videos}"
INSTALL_DIR="${INSTALL_DIR:-/opt/videoshare-storage}"
DATA_DIR="${DATA_DIR:-$INSTALL_DIR/data}"
ACCESS_KEY="${ACCESS_KEY:-$(openssl rand -hex 10)}"
SECRET_KEY="${SECRET_KEY:-$(openssl rand -hex 20)}"

echo "==> Installing dependencies (curl, unzip, ufw)"
apt-get update -qq
apt-get install -y -qq curl unzip ufw

echo "==> Fetching the latest SeaweedFS release"
mkdir -p "$INSTALL_DIR"
DOWNLOAD_URL=$(curl -fsSL https://api.github.com/repos/seaweedfs/seaweedfs/releases/latest \
    | grep '"browser_download_url"' \
    | grep -i 'linux_amd64\.zip"' \
    | grep -v large_disk \
    | grep -v volume_ \
    | head -1 \
    | cut -d '"' -f4)

if [ -z "$DOWNLOAD_URL" ]; then
    echo "Could not find a SeaweedFS linux_amd64 release asset. Aborting." >&2
    exit 1
fi

curl -fsSL "$DOWNLOAD_URL" -o /tmp/weed.zip
unzip -o -q /tmp/weed.zip -d "$INSTALL_DIR"
chmod +x "$INSTALL_DIR/weed"
rm -f /tmp/weed.zip

mkdir -p "$DATA_DIR"

echo "==> Writing S3 identity config (access key / secret for this node)"
cat > "$INSTALL_DIR/s3-config.json" <<EOF
{
  "identities": [
    {
      "name": "videoshare",
      "credentials": [
        { "accessKey": "$ACCESS_KEY", "secretKey": "$SECRET_KEY" }
      ],
      "actions": ["Read", "Write", "List", "Tagging", "Admin"]
    }
  ]
}
EOF
chmod 600 "$INSTALL_DIR/s3-config.json"

echo "==> Creating systemd service"
cat > /etc/systemd/system/videoshare-storage.service <<EOF
[Unit]
Description=VideoShare Storage Node (SeaweedFS S3 gateway)
After=network.target

[Service]
ExecStart=$INSTALL_DIR/weed server \\
    -dir=$DATA_DIR \\
    -s3 \\
    -s3.port=$S3_PORT \\
    -s3.config=$INSTALL_DIR/s3-config.json \\
    -master.port=9333 \\
    -volume.port=9334 \\
    -filer.port=9335 \\
    -ip=0.0.0.0
Restart=always
RestartSec=5
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF

systemctl daemon-reload
systemctl enable --now videoshare-storage

echo "==> Opening firewall"
ufw allow 22/tcp || true
ufw allow "${S3_PORT}/tcp" || true
ufw --force enable || true

echo "==> Waiting for the service to come up"
sleep 3
if ! systemctl is-active --quiet videoshare-storage; then
    echo "videoshare-storage did not start. Check: journalctl -u videoshare-storage -n 50" >&2
    exit 1
fi

PUBLIC_IP=$(curl -fsSL https://api.ipify.org 2>/dev/null || hostname -I | awk '{print $1}')

cat <<EOF

============================================================
 Storage node is up.

 Paste these into your VideoShare admin panel at
 /admin/storage -> Add Server:

   Name:             $(hostname)
   Internal endpoint: http://$PUBLIC_IP:$S3_PORT
   Public endpoint:    http://$PUBLIC_IP:$S3_PORT
   Region:             us-east-1
   Bucket:             $BUCKET
   Access key:         $ACCESS_KEY
   Secret key:         $SECRET_KEY

 These credentials are also saved on this server at:
   $INSTALL_DIR/s3-config.json

 Service management:
   systemctl status videoshare-storage
   journalctl -u videoshare-storage -f
============================================================
EOF
