// Asset reference model — represents a reference to an engine asset

import type { AssetMeta, AssetType } from '../../shared/types';

export class AssetRef {
    public readonly id: string;
    public readonly name: string;
    public readonly type: AssetType;
    public readonly sourcePath: string;
    public contentHash: string;

    constructor(meta: AssetMeta) {
        this.id = meta.id;
        this.name = meta.name;
        this.type = meta.type;
        this.sourcePath = meta.sourcePath;
        this.contentHash = meta.contentHash;
    }

    get displayName(): string {
        return `${this.name} (${this.type})`;
    }

    get extension(): string {
        const dot = this.sourcePath.lastIndexOf('.');
        return dot >= 0 ? this.sourcePath.slice(dot + 1) : '';
    }

    toMeta(): AssetMeta {
        return {
            id: this.id,
            name: this.name,
            type: this.type,
            sourcePath: this.sourcePath,
            contentHash: this.contentHash,
        };
    }
}
