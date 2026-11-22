#!/usr/bin/env bash
# Runs `termaster bench-remote` over real OpenSSH with a tc netem delay on loopback.
# Everything runs in a new user, network, and mount namespace: no root, no change to the
# host network, and the sshd files live on a tmpfs that disappears with the namespace.
#
# Needs: Linux, util-linux unshare with --map-auto (a subuid range), iproute2 tc with the
# netem module, and OpenSSH sshd and ssh.
#
# Usage: scripts/remote-ssh-bench.sh WORK_DIR TERMASTER_BINARY [bench-remote flags...]
set -euo pipefail

if [ "${TERMASTER_IN_NS:-}" != 1 ]; then
    export TERMASTER_IN_NS=1
    REAL_UID=$(id -u)
    export REAL_UID
    exec unshare --map-auto --map-root-user --net --mount "$0" "$@"
fi

WORK=$(realpath "$1")
BIN=$(realpath "$2")
shift 2

ip link set lo up
tc qdisc add dev lo root netem delay 25ms
mount -t tmpfs -o mode=755 tmpfs /mnt
# A private devpts, so sshd can give the session pty to the mapped user.
mount -t devpts -o newinstance,ptmxmode=0666,mode=0620,gid=5 devpts /dev/pts
mount --bind /dev/pts/ptmx /dev/ptmx
mkdir -p /mnt/bin /mnt/logs /mnt/sshd
chmod 1777 /mnt/logs
cp "$BIN" /mnt/bin/termaster

[ -f "$WORK/client_key" ] || ssh-keygen -q -t ed25519 -N "" -f "$WORK/client_key"
ssh-keygen -q -t ed25519 -N "" -f /mnt/sshd/host_key
cp "$WORK/client_key.pub" /mnt/sshd/authorized_keys
cat > /mnt/sshd/sshd_config <<CONFIG
Port 2299
ListenAddress 127.0.0.1
HostKey /mnt/sshd/host_key
AuthorizedKeysFile /mnt/sshd/authorized_keys
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PidFile /mnt/sshd/sshd.pid
CONFIG
chown -R "$REAL_UID:$REAL_UID" /mnt/sshd /mnt/bin

# sshd runs as a mapped non-root user, so it needs no privilege separation.
setpriv --reuid="$REAL_UID" --regid="$REAL_UID" --clear-groups \
    /usr/sbin/sshd -D -e -f /mnt/sshd/sshd_config 2>/mnt/sshd/sshd.log &
trap 'pkill -u "$REAL_UID" || true' EXIT
sleep 1

USER_NAME=$(getent passwd "$REAL_UID" | cut -d: -f1)
SSH="ssh -F /dev/null -i $WORK/client_key -o StrictHostKeyChecking=no"
SSH="$SSH -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -l $USER_NAME -p 2299 127.0.0.1"

mkdir -p "$WORK/remote-out"
cd "$WORK"
"$BIN" bench-remote --ssh "$SSH" --netem-dev lo --remote-bin /mnt/bin/termaster \
    --remote-dir /mnt/logs --out "$WORK/remote-out" "$@"
cp /mnt/logs/*.json "$WORK/remote-out/"
