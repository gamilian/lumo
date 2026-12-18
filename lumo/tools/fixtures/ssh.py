"""Local-only SSH fixture for the optional release check. Requires asyncssh."""
import asyncio
import os
from pathlib import Path
import sys
import tempfile

import asyncssh


async def main(target):
    host = '127.0.0.1'
    host_key = asyncssh.generate_private_key('ssh-ed25519')
    identity = asyncssh.generate_private_key('ssh-ed25519')
    public_key = identity.convert_to_public()

    class LocalSSH(asyncssh.SSHServer):
        def public_key_auth_supported(self):
            return True

        def validate_public_key(self, username, key):
            return username == 'fixture' and key == public_key

        def connection_requested(self, dest_host, dest_port, orig_host, orig_port):
            return dest_host == host and dest_port == target

    async with asyncssh.listen(host, 0, server_factory=LocalSSH,
                              server_host_keys=[host_key]) as server:
        with tempfile.TemporaryDirectory() as folder:
            key = Path(folder, 'id')
            identity.write_private_key(key)
            os.chmod(key, 0o600)
            known = Path(folder, 'hosts')
            port = server.get_port()
            known.write_bytes(f'[{host}]:{port} '.encode() + host_key.export_public_key())
            print(port, folder, flush=True)
            await asyncio.to_thread(sys.stdin.readline)


if __name__ == '__main__':
    asyncio.run(main(int(sys.argv[1])))
