// Generates netpet-config fixtures with the real `conf@10` library used by
// electron-store 8 (the Electron app's store). Run from a folder where
// `npm i conf@10` was done:  node gen-netpet.mjs <out-dir> <count>
import Conf from 'conf';
import fs from 'node:fs';
import path from 'node:path';

const [out, count = '3'] = process.argv.slice(2);
const data = {
  profiles: [
    { id: 'a1', name: 'core-rtr', type: 'ssh', folder: 'Lab/Core', host: '10.0.0.1', port: 22,
      username: 'admin', authMethod: 'password', password: 'hunter2', color: 'red' },
    { id: 'b2', name: 'bastion', type: 'ssh', folder: 'Lab', host: 'bastion.example', port: 2222,
      username: 'ops', authMethod: 'privateKey', privateKeyPath: '~/.ssh/id_ed25519', passphrase: 'pp' },
    { id: 'local', name: 'Local shell', type: 'local', folder: '', host: 'localhost', port: 0,
      username: '', authMethod: 'password' },
    { id: 'c3', name: 'edge-rtr-01', type: 'sim', flavor: 'cisco', folder: 'Simulated Lab',
      host: '10.20.0.1', port: 22, username: 'netops', authMethod: 'password', color: 'amber' },
    { host: 'legacy-only-host' },
  ],
  folders: ['Lab', 'Lab/Core', 'Simulated Lab'],
  seeded: true,
  knownHosts: { '10.0.0.1:22': 'SHA256:abc', 'bastion.example:2222': 'SHA256:def' },
  aiSettings: { provider: 'anthropic', apiKey: 'sk-test', model: 'claude-x' },
  encryptionSeed: 'deadbeef',
};
for (let i = 1; i <= Number(count); i++) {
  const dir = fs.mkdtempSync(path.join(out, 'gen-'));
  const c = new Conf({ cwd: dir, configName: 'netpet-config', encryptionKey: 'netpet-local-v1', projectName: 'x' });
  c.store = data;
  fs.copyFileSync(path.join(dir, 'netpet-config.json'), path.join(out, `netpet-config-${i}.json`));
  fs.rmSync(dir, { recursive: true });
}
