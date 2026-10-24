#!/bin/sh
# Run INSIDE sony; check the installed image, without provisioning any paths.
set -eu
for path in adm app_tmp data eap_user eap_vsh hdd host hostapp mnt preinst \
    preinst2 system system_ex update usb; do
    test -d "/$path"
    test "$(stat -f '%Lp:%u:%g' "/$path")" = 777:0:0
done
for path in system_data system_tmp user user/data; do
    test -d "/$path"
    test "$(stat -f '%Lp:%u:%g' "/$path")" = 755:0:0
done
echo 'jail-tree: retail directories, modes and configured owners PASS'
