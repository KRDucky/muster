#!/bin/sh
# Tests a bare-metal tarball on every supported distribution: for each, boots
# systemd in a container, runs install.sh, starts the service against
# PostgreSQL, checks readiness (media on), creates an administrator, signs
# in, and upgrades in place.
#
#   deploy/test/install-matrix.sh muster-<version>-linux-<arch>.tar.gz [image...]
#
# Needs Docker able to run privileged containers (systemd needs cgroups).
# Every container, network and image it makes is named muster-insttest-*
# and removed at the end.
set -eu

# The supported distributions (DEPLOYMENT.md, "Bare metal").
SUPPORTED="debian:12 debian:13 ubuntu:24.04 ubuntu:26.04 ubuntu:26.10 fedora:44 fedora:45"

tarball=$(realpath "$1")
shift
images=${*:-$SUPPORTED}
name=$(basename "$tarball" .tar.gz)
dir=$(dirname "$tarball")
run=muster-insttest-$$
docker=${DOCKER:-docker}

cleanup() {
    $docker rm -f "$run" "$run-pg" >/dev/null 2>&1 || true
    $docker network rm "$run-net" >/dev/null 2>&1 || true
    # shellcheck disable=SC2086 # $docker may carry options (DOCKER="docker --context x")
    $docker image ls -q --filter "reference=$run-*" | xargs -r $docker rmi -f >/dev/null 2>&1 || true
}
trap cleanup EXIT INT TERM

$docker network create "$run-net" >/dev/null
$docker run -d --name "$run-pg" --network "$run-net" \
    -e POSTGRES_DB=muster -e POSTGRES_USER=muster -e POSTGRES_PASSWORD=insttest-only \
    postgres:19 >/dev/null

# By address: a distribution's own resolver (systemd-resolved on Fedora)
# cannot reach Docker's embedded DNS from inside a container.
pg=$($docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$run-pg")

failed=
for image in $images; do
    echo "=== $image"
    tag="$run-$(echo "$image" | tr ':.' '--')"
    db="muster_$(echo "$image" | tr ':.-' '___')"
    case "$image" in
        fedora:*) setup="dnf -y -q install systemd curl jq shadow-utils util-linux tar gzip findutils && dnf clean all" ;;
        *) setup="apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends systemd systemd-sysv curl ca-certificates jq >/dev/null && rm -rf /var/lib/apt/lists/*" ;;
    esac
    if ! printf 'FROM %s\nRUN %s\nCMD ["/sbin/init"]\n' "$image" "$setup" |
        $docker build -q -t "$tag" - >/dev/null; then
        echo "FAIL $image: could not build the test image"
        failed="$failed $image"
        continue
    fi
    $docker rm -f "$run" >/dev/null 2>&1 || true
    $docker run -d --name "$run" --network "$run-net" --privileged --cgroupns=host \
        -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock \
        -v "$dir:/dist:ro" "$tag" >/dev/null
    $docker exec "$run" sh -c 'for i in $(seq 60); do s=$(systemctl is-system-running 2>/dev/null); case "$s" in running|degraded) exit 0;; esac; sleep 1; done; exit 1' || true
    $docker exec "$run-pg" sh -c "until pg_isready -q -h 127.0.0.1 -U muster; do sleep 1; done; createdb -U muster $db"
    if $docker exec -i -e NAME="$name" -e PG="$pg" -e DB="$db" "$run" sh -eu <<'EOF'
cd /root && tar xzf "/dist/$NAME.tar.gz" && cd "$NAME"
./install.sh >/dev/null
sed -i "s|^DATABASE_URL=.*|DATABASE_URL=postgresql://muster:insttest-only@$PG:5432/$DB|; s|^MUSTER_MEDIA_LISTEN_IP=.*|MUSTER_MEDIA_LISTEN_IP=127.0.0.1|; s|^MUSTER_MEDIA_ANNOUNCED_ADDRESS=.*|#&|" /etc/muster/muster.env
systemctl enable --now muster >/dev/null 2>&1
ready() {
    for i in $(seq 60); do
        # Only on a real answer: jq 1.6 (Debian 12) passes -e on empty input.
        if body=$(curl -fsS http://127.0.0.1:8780/health/ready 2>/dev/null) && [ -n "$body" ] &&
            echo "$body" | jq -e '.status == "ready" and .database == "ok" and .storage == "ok" and .media == "ok"' >/dev/null; then
            return 0
        fi
        sleep 1
    done
    journalctl -u muster --no-pager | tail -20
    return 1
}
ready
test "$(systemctl show muster -p User --value)" = muster
printf '%s\n' insttest_admin 'insttest-password-123' |
    runuser -u muster -- sh -c 'set -a; . /etc/muster/muster.env; exec muster-server create-admin' >/dev/null
login=$(curl -fsS -H 'Content-Type: application/json' \
    -d '{"username":"insttest_admin","password":"insttest-password-123"}' \
    http://127.0.0.1:8780/api/v1/auth/login)
[ -n "$login" ] && echo "$login" | jq -e '.accessToken' >/dev/null
before=$(systemctl show muster -p MainPID --value)
./install.sh >/dev/null
sleep 1
after=$(systemctl show muster -p MainPID --value)
test "$before" != "$after"
grep -q insttest-only /etc/muster/muster.env
ready
. /etc/os-release
echo "ok: $PRETTY_NAME, glibc $(getconf GNU_LIBC_VERSION | cut -d' ' -f2)"
EOF
    then :; else
        echo "FAIL $image"
        failed="$failed $image"
    fi
    $docker rm -f "$run" >/dev/null
    $docker rmi -f "$tag" >/dev/null 2>&1 || true
done

if [ -n "$failed" ]; then
    echo "Failed:$failed"
    exit 1
fi
echo "All passed: $images"
