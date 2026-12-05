const fields = new Set(['document', 'geometry', 'transforms', 'materials', 'camera', 'lights', 'environment', 'presentation']);
export class Preview {
  #session = 0;
  #revision = 0;
  #pending;
  #current;
  #shown = 0;
  #mode;
  #serial = 0;
  #frame;
  #dirty = new Set();
  open() {
    this.#session++;
    this.#revision = 0;
    this.#shown = 0;
    this.#pending = undefined;
    this.#current = undefined;
    this.#frame = undefined;
    this.#mode = undefined;
    this.#dirty.clear();
  }
  edit(changes, {interacting = false} = {}) {
    if (!this.#session || !changes.length || changes.some(x => !fields.has(x))) {
      throw new TypeError('open preview and use known change kinds');
    }
    for (const change of changes) this.#dirty.add(change);
    this.#pending = {interacting};
    return ++this.#revision;
  }
  // An owner can request a refined view once a drag settles without falsely
  // bumping the CAD/shot revision.
  settle() {
    if (this.#pending) this.#pending.interacting = false;
    else if (this.#mode === 'interactive') this.#pending = {interacting:false};
  }
  next() {
    if (!this.#pending) return null;
    const {interacting} = this.#pending;
    const changed = [...this.#dirty];
    this.#pending = undefined;
    const old = this.#current?.work;
    const identity = Object.freeze({session:this.#session, revision:this.#revision, serial:++this.#serial});
    this.#current = {work: identity, sample:0};
    this.#mode = interacting ? 'interactive' : 'refine';
    const updates = {
      geometry: changed.includes('document') || changed.includes('geometry'),
      transforms: changed.includes('transforms'),
      materials: changed.includes('materials'),
      transport: changed.some(f=>f!=='presentation'),
      presentation: changed.includes('presentation'),
    };
    return {identity, cancel:old ?? null, updates, mode:this.#mode};
  }
  accept(frame) {
    const {session,revision,serial,sample} = frame;
    const work = this.#current?.work;
    if (!work || !Number.isSafeInteger(sample) || sample <= this.#current.sample ||
        session!==this.#session || revision!==this.#revision || serial!==work.serial) return false;
    this.#current.sample = sample;
    this.#shown = revision;
    this.#frame = frame;
    this.#dirty.clear();
    return true;
  }
  get display() {
    return {frame:this.#frame, isStale:this.#shown!==this.#revision};
  }
}
