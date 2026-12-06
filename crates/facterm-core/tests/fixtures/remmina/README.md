# Remmina fixtures

All files here are SYNTHESIZED for the tests; none comes from a real
installation. They follow the Remmina sources (`remmina_file.c`,
`remmina_ssh.c`, `remmina_crypt.c`, protocol plugins) and GLib's key file
rules. Addresses are RFC 5737 / RFC 3849 documentation ranges and
`example.com`.

`remmina.pref` holds a random `secret` generated for these tests. The
encrypted `password=` values were produced independently of facterm with
OpenSSL (`openssl enc -des-ede3-cbc -K <secret[0..24]> -iv <secret[24..32]>
-nopad` on the password padded with NUL bytes to the next multiple of 8,
then base64), which is what `remmina_crypt_encrypt` does:

| value | file |
|---|---|
| `Corr3ct-Horse` | web01-crlf-bom.remmina |
| `tunnel-pw-01` | dc01-rdp.remmina, kvm-vnc.remmina (tunnel) |
| `vnc!pass` | kvm-vnc.remmina |
| `key-passphrase-x` | core-switch.remmina |
| `exactly8` | exactly8-password.remmina (8 bytes: a whole block of NULs is added) |
