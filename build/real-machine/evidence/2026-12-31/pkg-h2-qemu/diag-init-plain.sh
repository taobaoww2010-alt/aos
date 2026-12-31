#!/bin/busybox sh
/bin/busybox mount -t proc proc /proc
/bin/busybox mount -t sysfs sys /sys
/bin/busybox mount -t devtmpfs dev /dev
/bin/busybox ip link set lo up
export LD_LIBRARY_PATH=/usr/lib
/usr/bin/aos-tls-fixture --port 19446 --cert /etc/aos-h2/leaf-ok-rsa.pem --key /etc/aos-h2/leaf-ok-rsa.key --body /etc/aos-h2/body.html > /tmp/fix-rsa.log 2>&1 &
/usr/bin/aos-tls-fixture --port 19443 --cert /etc/aos-h2/leaf-ok.pem --key /etc/aos-h2/leaf-ok.key --body /etc/aos-h2/body.html > /tmp/fix-ec.log 2>&1 &
sleep 1
/bin/busybox cat /tmp/fix-rsa.log /tmp/fix-ec.log
echo DIAG_RSA
/usr/bin/dbg_tls 127.0.0.1 19446 /etc/aos-h2/ca.pem
echo DIAG_RSA_RC=$?
echo DIAG_EC
/usr/bin/dbg_tls 127.0.0.1 19443 /etc/aos-h2/ca.pem
echo DIAG_EC_RC=$?
echo DIAG_FIXLOG
/bin/busybox cat /tmp/fix-rsa.log
echo DIAG_DONE
/bin/busybox poweroff -f
