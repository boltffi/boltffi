const CALLBACK_NAMESPACE_START = 0x80000000;
const CALLBACK_NAMESPACE_END = 0xffffffff;
const CALLBACK_NAMESPACE_SIZE = 0x80000000;
function nextCallbackHandle(handle) {
    return handle === CALLBACK_NAMESPACE_END ? CALLBACK_NAMESPACE_START : handle + 1;
}
export class CallbackRegistry {
    constructor(name) {
        this.entries = new Map();
        this.nextHandle = CALLBACK_NAMESPACE_START;
        this.name = name;
    }
    register(value) {
        if (this.entries.size >= CALLBACK_NAMESPACE_SIZE) {
            throw new Error(`${this.name} callback handle namespace exhausted`);
        }
        let handle = this.nextHandle;
        const start = handle;
        while (this.entries.has(handle)) {
            handle = nextCallbackHandle(handle);
            if (handle === start) {
                throw new Error(`${this.name} callback handle namespace exhausted`);
            }
        }
        this.nextHandle = nextCallbackHandle(handle);
        this.entries.set(handle, { value, references: 1 });
        return handle;
    }
    get(handle) {
        const key = handle >>> 0;
        const entry = this.entries.get(key);
        if (!entry) {
            throw new Error(`${this.name} callback handle ${key} not found`);
        }
        return entry.value;
    }
    retain(handle) {
        const key = handle >>> 0;
        const entry = this.entries.get(key);
        if (!entry) {
            throw new Error(`cannot retain unknown ${this.name} callback handle ${key}`);
        }
        entry.references += 1;
        return key;
    }
    release(handle) {
        const key = handle >>> 0;
        const entry = this.entries.get(key);
        if (!entry) {
            throw new Error(`cannot release unknown ${this.name} callback handle ${key}`);
        }
        entry.references -= 1;
        if (entry.references === 0) {
            this.entries.delete(key);
        }
    }
}
//# sourceMappingURL=callback.js.map