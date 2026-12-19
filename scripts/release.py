#!/usr/bin/env python3
"""校验四个客户端附件，按版本生成发布说明和 SHA-256 校验表。"""

import hashlib
import json
import os
from pathlib import Path
import re
import struct
import sys

ROOT = Path('release-assets')
TARGETS = {
    'windows-amd64': ('.exe', 0x8664),
    'windows-arm64': ('.exe', 0xAA64),
    'linux-amd64': ('', 62),
    'macos-arm64': ('', 0x100000C),
}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(path):
    checksum = hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            checksum.update(block)
    return checksum.hexdigest()


def executable(path, platform, machine, tag):
    data = path.read_bytes()
    require(64 <= len(data) <= 128 * 1024 * 1024, f'{path.name}：尺寸异常')
    if platform.startswith('windows-'):
        start = struct.unpack_from('<I', data, 60)[0]
        valid = (data[:2] == b'MZ' and 64 <= start <= len(data) - 26
                 and data[start:start+4] == b'PE\x00\x00'
                 and struct.unpack_from('<H', data, start+4)[0] == machine
                 and data[start+24:start+26] == b'\x0b\x02')
    elif platform.startswith('linux-'):
        valid = (data[:7] == b'\x7fELF\x02\x01\x01'
                 and struct.unpack_from('<H', data, 18)[0] == machine)
    else:
        # Mach-O 的 CPU subtype 与构建目标选项有关，不参与版本筛选。
        magic, cpu, _, filetype = struct.unpack_from('<IIII', data)
        valid = (magic, cpu, filetype) == (0xFEEDFACF, machine, 2)
    require(valid, f'{path.name}：可执行格式或架构不符')
    require(f'ica-native  {tag}'.encode() in data, f'{path.name}：找不到内嵌版本 {tag}')


def prepare(tag, files):
    require({p.name for p in ROOT.iterdir()} == set(files), '构建附件的名称或数量不符')
    for name, (platform, machine) in files.items():
        executable(ROOT / name, platform, machine, tag)
    sums = ''.join(f'{digest(ROOT / name)}  {name}\n' for name in sorted(files))
    (ROOT / 'SHA256SUMS').write_text(sums, encoding='ascii')
    changelog = Path('CHANGELOG.md').read_text(encoding='utf-8')
    parts = re.split(r'^## (?=\[)', changelog, flags=re.MULTILINE)
    notes = [s for s in parts if s.startswith(f'[{tag}] ')]
    require(len(notes) == 1, f'更新日志缺少 {tag} 的独立章节')
    repo = os.environ.get('GITHUB_REPOSITORY', 'shenjackyuanjie/ica-native')
    text = (f'# ica-native {tag}\n\n' + notes[0].split('\n', 1)[1].strip()
            + '\n\n## 下载与校验\n\n'
            + '- Windows：选择 `windows-amd64` 或 `windows-arm64` 的 EXE。\n'
            + '- Linux x64 / macOS ARM64：下载对应可执行文件，首次运行前用 `chmod +x` 添加执行权限。'
              ' macOS 为未签名的命令行启动产物，不提供签名安装包。\n'
            + '- 附件大小和 SHA-256 已核验；摘要列在 `SHA256SUMS`。\n'
            + f'- [完整更新日志](https://github.com/{repo}/blob/{tag}/CHANGELOG.md)\n')
    Path('release-notes.md').write_text(text, encoding='utf-8')


def verify(tag, files, source, draft):
    release = json.loads(Path(source).read_text(encoding='utf-8'))
    require(release['tagName'] == tag and release['isDraft'] == draft
            and release['isPrerelease'] == ('-rc.' in tag)
            and release['targetCommitish'] == os.environ['GITHUB_SHA'], 'Release 元数据不符')
    assets = {asset['name']: asset for asset in release['assets']}
    names = set(files) | {'SHA256SUMS'}
    require(len(release['assets']) == len(names) and set(assets) == names, '上传附件数量或名称不符')
    for name in names:
        path = ROOT / name
        remote = assets[name]
        require(remote['state'] == 'uploaded' and remote['size'] == path.stat().st_size
                and remote['digest'] == f'sha256:{digest(path)}', f'{name}：上传摘要不符')


if __name__ == '__main__':
    command, version, *args = sys.argv[1:]
    require(re.fullmatch(r'\d+\.\d+\.\d+(?:-rc\.\d+)?', version), '版本号无效')
    manifest = {f'ica-native-{platform}-{version}{suffix}': (platform, machine)
                for platform, (suffix, machine) in TARGETS.items()}
    if command == 'prepare' and not args:
        prepare(version, manifest)
    elif command == 'verify' and len(args) == 2 and args[1] in ('true', 'false'):
        verify(version, manifest, args[0], args[1] == 'true')
    else:
        raise SystemExit('用法：release.py prepare <标签> | verify <标签> <GitHub JSON> <true|false>')
