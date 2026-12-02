#!/bin/sh
set -eu

# Sample input: --system --timeout=2 --auto-start=no call org.bluez /org/bluez/hci0 org.freedesktop.DBus.Properties Get ss org.bluez.Adapter1 Powered
if [ "$#" -ne 11 ] ||
    [ "$1" != --system ] || [ "$2" != --timeout=2 ] || [ "$3" != --auto-start=no ] ||
    [ "$4" != call ] || [ "$5" != org.bluez ] || [ "$6" != /org/bluez/hci0 ] ||
    [ "$7" != org.freedesktop.DBus.Properties ] || [ "$8" != Get ] || [ "$9" != ss ]; then
    exit 2
fi
shift 9

if [ "$1" = org.bluez.Adapter1 ] && [ "$2" = Powered ]; then
    [ -z "${PODS_TEST_NO_BLUEZ:-}" ] || exit 1
    printf 'v b true\n'
elif [ "$1" = org.bluez.AdvertisementMonitorManager1 ] && [ "$2" = SupportedMonitorTypes ]; then
    if [ -n "${PODS_TEST_MONITOR:-}" ]; then
        printf 'v as 1 "or_patterns"\n'
    else
        printf 'v as 0\n'
    fi
else
    exit 2
fi
