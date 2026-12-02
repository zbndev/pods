# Real busctl against a private D-Bus whose org.bluez never answers; callers set fixture and put stubs first on PATH.

bluez_bus_dir=
bluez_bus_address=
bluez_bus_pids=()
# Far below the 25 s D-Bus default and far above the probes' own 2 s timeout.
bluez_bus_cap_s=8
# The probes' own 2 s timeout less half a second of slack: a silent case quicker than this never waited for it.
bluez_bus_floor_ms=1500
# Fifty tries a tenth of a second apart, each under its own timeout, for the private bus and its peer to come up.
bluez_bus_tries=50

# Prints the host's own copy of a program, skipping every fixture folder, whose stubs stand in for it.
bluez_host_command() {
    local dir dirs
    IFS=: read -ra dirs <<< "$PATH"
    for dir in "${dirs[@]}"; do
        if [[ $dir == /?* && $dir != "$fixture"/* && -f $dir/$1 && -x $dir/$1 ]]; then
            printf '%s\n' "$dir/$1"
            return 0
        fi
    done
    return 1
}

# Succeeds when the host can run the real busctl case, and names the first thing missing.
bluez_bus_can_run() {
    local tool
    for tool in busctl dbus-daemon python3 timeout sleep getent; do
        if ! bluez_host_command "$tool" > /dev/null; then
            printf 'the real busctl BlueZ case needs %s on PATH\n' "$tool" >&2
            return 1
        fi
    done
    # dbus-daemon will not start for a uid with no passwd entry, as in a container run under setpriv.
    if ! "$(bluez_host_command getent)" passwd "$UID" > /dev/null; then
        printf 'the real busctl BlueZ case needs a passwd entry for uid %s\n' "$UID" >&2
        return 1
    fi
}

# Prints the bus and peer logs and fails, so a private bus that never came up says why.
bluez_bus_show_logs() {
    local log
    for log in "$bluez_bus_dir/bus.log" "$bluez_bus_dir/peer.log"; do
        if [[ -f $log ]]; then cat -- "$log" >&2; fi
    done
    return 1
}

# Sample input: ss org.bluez.Adapter1 Powered, the body of the Properties.Get call the peer swallows.
bluez_bus_write_peer() {
    cat > "$bluez_bus_dir/peer.py" <<'PEER'
# A stdlib peer, since dbus-test-tool ships only in the dbus-tests package on Debian and Ubuntu.
import os, socket, struct, sys

bus_path, seen_path = sys.argv[1], sys.argv[2]


def pad(data, size):
    return data + b"\0" * (-len(data) % size)


def field(code, sig, value):
    raw = value.encode()
    size = bytes([len(raw)]) if sig == "g" else struct.pack("<I", len(raw))
    return bytes([code, 1, ord(sig), 0]) + size + raw + b"\0"


def bus_call(serial, member, sig="", body=b""):
    fields = [field(1, "o", "/org/freedesktop/DBus"), field(2, "s", "org.freedesktop.DBus"),
              field(3, "s", member), field(6, "s", "org.freedesktop.DBus")]
    if sig:
        fields.append(field(8, "g", sig))
    array = b""
    for item in fields:
        array = pad(array, 8) + item
    header = b"l\x01\x00\x01" + struct.pack("<III", len(body), serial, len(array)) + array
    return pad(header, 8) + body


sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.connect(bus_path)
sock.sendall(b"\0AUTH EXTERNAL " + str(os.getuid()).encode().hex().encode() + b"\r\n")
if not sock.recv(4096).startswith(b"OK "):
    sys.exit("BlueZ peer: the private bus refused AUTH EXTERNAL")
sock.sendall(b"BEGIN\r\n")
name = b"org.bluez"
# Flag 4 is DO_NOT_QUEUE, so the request either owns the name at once or fails.
request = pad(struct.pack("<I", len(name)) + name + b"\0", 4) + struct.pack("<I", 4)
sock.sendall(bus_call(1, "Hello") + bus_call(2, "RequestName", "su", request))
tail = b""
while True:
    chunk = sock.recv(65536)
    if not chunk:
        break
    tail = (tail + chunk)[-65536:]
    if b"org.bluez.Adapter1" in tail and not os.path.exists(seen_path):
        open(seen_path, "w").close()
PEER
}

# Writes the bus configuration, and for an activatable BlueZ a service whose start leaves its pid in a marker.
bluez_bus_write_config() {
    local mode=$1 xml_dir
    mkdir -- "$bluez_bus_dir/services"
    xml_dir=$("$(bluez_host_command python3)" -I -c 'import html, sys; print(html.escape(sys.argv[1], quote=False))' \
        "$bluez_bus_dir")
    printf '%s\n' '<busconfig>' '  <type>session</type>' "  <listen>$bluez_bus_address</listen>" \
        '  <auth>EXTERNAL</auth>' "  <servicedir>$xml_dir/services</servicedir>" \
        '  <policy context="default">' '    <allow send_destination="*"/>' '    <allow receive_sender="*"/>' \
        '    <allow own="*"/>' \
        '  </policy>' '</busconfig>' > "$bluez_bus_dir/bus.conf"
    if [[ $mode == activatable ]]; then
        printf '#!/bin/sh\nprintf "%%s\\n" "$$" > "%s"\nexec "%s" 30\n' \
            "$bluez_bus_dir/activated" "$(bluez_host_command sleep)" > "$bluez_bus_dir/bluez-service"
        chmod 0755 -- "$bluez_bus_dir/bluez-service"
        printf '[D-BUS Service]\nName=org.bluez\nExec=%s\n' "$bluez_bus_dir/bluez-service" \
            > "$bluez_bus_dir/services/org.bluez.service"
    fi
}

# Asks the private bus one question with the real busctl, whose Hello keeps the 25 s default, and prints its answer.
bluez_bus_ask() {
    DBUS_SYSTEM_BUS_ADDRESS="$bluez_bus_address" "$(bluez_host_command timeout)" -k 1 2 \
        "$bluez_bus_dir/bin/busctl" --system --timeout=2 \
        call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus "$@"
}

# Retries a bus question until its answer holds the expected text, giving up after bluez_bus_tries.
bluez_bus_wait_for() {
    local expected=$1 answer try sleep_cmd
    shift
    sleep_cmd=$(bluez_host_command sleep)
    for ((try = 0; try < bluez_bus_tries; try++)); do
        answer=$(bluez_bus_ask "$@" 2> /dev/null) || answer=
        if [[ $answer == *"$expected"* ]]; then return 0; fi
        "$sleep_cmd" 0.1
    done
    printf 'the private bus never answered %s to %s\n' "$expected" "$*" >&2
    return 1
}

# Starts the private bus in a new fixture folder, with a silent org.bluez owner or only an org.bluez service file.
bluez_bus_start() {
    local mode=$1
    # Every character here needs a D-Bus address or bus XML escape, so a missing escape fails the case.
    bluez_bus_dir="$fixture/bluez-bus;&<~%-$mode"
    # D-Bus takes only [-0-9A-Za-z_/.*] unescaped, and quote() never escapes "~".
    bluez_bus_address=$("$(bluez_host_command python3)" -I -c \
        'import sys; from urllib.parse import quote; print("unix:path=" + quote(sys.argv[1], safe="/._-*").replace("~", "%7E"))' \
        "$bluez_bus_dir/bus")
    mkdir -- "$bluez_bus_dir" "$bluez_bus_dir/bin"
    ln -s -- "$(bluez_host_command busctl)" "$bluez_bus_dir/bin/busctl"
    bluez_bus_write_config "$mode"
    "$(bluez_host_command dbus-daemon)" --nofork --nopidfile --config-file="$bluez_bus_dir/bus.conf" \
        < /dev/null > "$bluez_bus_dir/bus.log" 2>&1 &
    bluez_bus_pids+=("$!")
    bluez_bus_wait_for 's "org.freedesktop.DBus"' GetNameOwner s org.freedesktop.DBus || bluez_bus_show_logs
    if [[ $mode == silent ]]; then
        bluez_bus_write_peer
        "$(bluez_host_command python3)" -I "$bluez_bus_dir/peer.py" "$bluez_bus_dir/bus" "$bluez_bus_dir/seen" \
            < /dev/null > "$bluez_bus_dir/peer.log" 2>&1 &
        bluez_bus_pids+=("$!")
        bluez_bus_wait_for 'b true' NameHasOwner s org.bluez || bluez_bus_show_logs
    else
        bluez_bus_wait_for '"org.bluez"' ListActivatableNames || bluez_bus_show_logs
        bluez_bus_wait_for 'b false' NameHasOwner s org.bluez || bluez_bus_show_logs
    fi
}

# Stops the activated service if one ran, then the peer and the bus, and reaps the two this shell started.
bluez_bus_stop() {
    local pid
    if [[ -n $bluez_bus_dir && -f $bluez_bus_dir/activated ]]; then
        read -r pid < "$bluez_bus_dir/activated" || pid=
        if [[ $pid =~ ^[0-9]+$ ]]; then kill "$pid" 2> /dev/null || true; fi
    fi
    for pid in "${bluez_bus_pids[@]}"; do
        kill "$pid" 2> /dev/null || true
        wait "$pid" 2> /dev/null || true
    done
    bluez_bus_pids=()
    bluez_bus_dir=
    bluez_bus_address=
}

# Runs one installer command against the private bus and checks that the probes give up within the cap.
bluez_bus_case() {
    local mode=$1 status=0 started elapsed_ms dir probe_started=0
    shift
    bluez_bus_start "$mode"
    dir=$bluez_bus_dir
    started=${EPOCHREALTIME/[.,]/}
    DBUS_SYSTEM_BUS_ADDRESS="$bluez_bus_address" PATH="$bluez_bus_dir/bin:$PATH" \
        "$(bluez_host_command timeout)" -k 1 "$bluez_bus_cap_s" "$@" > "$fixture/result.log" 2>&1 || status=$?
    elapsed_ms=$(((${EPOCHREALTIME/[.,]/} - started) / 1000))
    if [[ $mode == activatable ]]; then
        if [[ -e $dir/activated ]]; then probe_started=1; fi
        # The bus itself must be able to start the service, or a missing marker proves nothing.
        bluez_bus_ask StartServiceByName su org.bluez 0 > /dev/null 2>&1 || true
    fi
    bluez_bus_stop
    printf 'BlueZ %s case finished in %d ms with status %d\n' "$mode" "$elapsed_ms" "$status"
    if ((status == 124 || status == 137)); then
        printf 'the BlueZ probes still ran after %d s\n' "$bluez_bus_cap_s" >&2
        return 1
    fi
    if ((status != 0)) || ! grep -Fq 'Pods could not ask BlueZ about hci0' "$fixture/result.log"; then
        printf 'the BlueZ %s case did not end with the BlueZ hint\n' "$mode" >&2
        return 1
    fi
    if [[ $mode == silent && ! -f $dir/seen ]]; then
        printf 'the silent BlueZ peer never received the Adapter1 probe\n' >&2
        return 1
    fi
    if [[ $mode == silent ]] && ((elapsed_ms < bluez_bus_floor_ms)); then
        printf 'the silent BlueZ case ended in %d ms, before the probe timeout could fire\n' "$elapsed_ms" >&2
        return 1
    fi
    if ((probe_started)); then
        printf 'the BlueZ probe started the org.bluez service\n' >&2
        return 1
    fi
    if [[ $mode == activatable && ! -e $dir/activated ]]; then
        printf 'the private bus could not start its org.bluez service, so the probe check proves nothing\n' >&2
        return 1
    fi
}
