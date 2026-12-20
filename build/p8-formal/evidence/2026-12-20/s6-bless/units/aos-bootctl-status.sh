#!/bin/sh
echo AOS_BOOTCTL_STATUS_BEGIN > /dev/console
/usr/bin/bootctl --esp-path=/boot status 2>&1 | head -40 > /dev/console
echo AOS_BOOTCTL_STATUS_END > /dev/console
