#!/usr/bin/env python3
"""检查语言包 key、占位符、重复项和界面硬编码中文。"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCALES = ROOT / "locales"
SOURCE = ROOT / "src"


def load_locale(path):
    duplicates = []

    def hook(pairs):
        seen = {}
        for key, value in pairs:
            if key in seen:
                duplicates.append(key)
            seen[key] = value
        return seen

    data = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=hook)
    return data, duplicates


def placeholders(text):
    return set(re.findall(r"\{([a-zA-Z_][a-zA-Z0-9_]*)\}", text))


def texts(value):
    if isinstance(value, str):
        return [value]
    if isinstance(value, dict):
        return [v for v in value.values() if isinstance(v, str)]
    return []


def main():
    errors = []
    locales = {}
    for path in sorted(LOCALES.glob("*.json")):
        data, dup = load_locale(path)
        locales[path.stem] = data
        if dup:
            errors.append(f"{path.name}: 重复 key: {', '.join(sorted(set(dup)))}")
    if "zh-CN" not in locales or "en-US" not in locales:
        print("缺少 zh-CN.json 或 en-US.json", file=sys.stderr)
        return 1

    base = set(locales["zh-CN"])
    for code, data in locales.items():
        extra = set(data) - base
        missing = base - set(data)
        if missing:
            errors.append(f"{code}: 缺少 {len(missing)} 个 key: {', '.join(sorted(missing))}")
        if extra:
            errors.append(f"{code}: 多出 {len(extra)} 个 key: {', '.join(sorted(extra))}")

    for key in sorted(base):
        zh = placeholders(" ".join(texts(locales["zh-CN"][key])))
        en = placeholders(" ".join(texts(locales["en-US"][key])))
        if zh != en:
            errors.append(f"{key}: 占位符不一致 zh={sorted(zh)} en={sorted(en)}")

    used = set()
    pattern = re.compile(r'i18n::(?:t|tf|tfv|tn|t_for|tn_for)\(\s*"([^"]+)"')
    for path in SOURCE.glob("*.rs"):
        used.update(pattern.findall(path.read_text(encoding="utf-8")))
    undefined = used - base
    if undefined:
        errors.append(f"代码使用但语言包缺失: {', '.join(sorted(undefined))}")

    cjk = re.compile(r'"([^"\\]*(?:\\.[^"\\]*)*)"')
    hardcoded = []
    for path in SOURCE.glob("*.rs"):
        if path.name == "i18n.rs":
            continue
        for line_no, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            code = line.split("//", 1)[0]
            for match in cjk.finditer(code):
                if re.search(r"[\u4e00-\u9fff]", match.group(1)):
                    hardcoded.append(f"{path.name}:{line_no}: {match.group(1)}")
    if hardcoded:
        errors.append("界面代码仍有中文硬编码:\n  " + "\n  ".join(hardcoded))

    unused = base - used
    if unused:
        print(f"提示: {len(unused)} 个 key 未被静态扫描到（可能通过常量或动态拼接使用）")

    if errors:
        print("\n".join("错误: " + e for e in errors), file=sys.stderr)
        return 1
    print(f"通过: {len(base)} 个 key，zh-CN/en-US 对等，占位符一致，未发现硬编码中文")
    return 0


if __name__ == "__main__":
    sys.exit(main())
