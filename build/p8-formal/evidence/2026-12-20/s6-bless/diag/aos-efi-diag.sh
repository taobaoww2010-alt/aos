#!/bin/sh
# Dump EFI variables and boot-counting state to serial console for S6 diagnosis.
echo AOS_EFI_DIAG_BEGIN > /dev/console
echo "--- is /sys/firmware/efi present ---" > /dev/console
ls -ld /sys/firmware/efi 2>&1 > /dev/console
echo "--- efivars before mount ---" > /dev/console
ls -la /sys/firmware/efi/efivars/ 2>&1 > /dev/console
echo "--- try mount efivarfs ---" > /dev/console
mount -t efivarfs efivarfs /sys/firmware/efi/efivars 2>&1 > /dev/console
echo "--- efivars after mount ---" > /dev/console
ls /sys/firmware/efi/efivars/ 2>&1 > /dev/console
echo "--- LoaderBootCountPath ---" > /dev/console
od -c /sys/firmware/efi/efivars/LoaderBootCountPath-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f 2>&1 | head -20 > /dev/console
echo "--- bless status ---" > /dev/console
/usr/lib/systemd/systemd-bless-boot status 2>&1 > /dev/console
echo AOS_EFI_DIAG_END > /dev/console
