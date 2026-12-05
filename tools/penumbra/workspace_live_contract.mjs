// Headless ownership and back-pressure contract. Host actions are data; no
// unimplemented desktop or renderer RPC is invoked by this reference.
import {nativeId,sameJob} from './workspace_job_identity.mjs';
import {penumbraCheckpoint} from './workspace_checkpoint_gate.mjs';
export {nativeId,sameJob} from './workspace_job_identity.mjs';
const TRANSPORT = new Set(['document', 'geometry', 'transforms', 'materials', 'camera', 'lights', 'environment']);
const PRESERVES_SCENE = new Set(['width', 'height', 'samples', 'max_depth', 'supersampling', 'denoise']);
const integer = n => Number.isSafeInteger(n) && n >= 0;
const copy = v => structuredClone(v);
const TERMINAL = new Set(['cancelled', 'completed', 'failed']);
const PHASE = new Set(['queued', 'preparing', 'running', 'encoding', 'cancelling', ...TERMINAL]);



export const EXECUTOR = 'penumbra';

export function finalIntent(generation, shot) {
  if (!integer(generation)) throw new TypeError("invalid generation");
  return {action:"startFinal", executor:EXECUTOR, generation, shot:copy(shot)};
}

export function applyPreset(shot, which, name, resolved) {
  const allowed = which === 'scene' ? ['Studio', 'Workbench', 'Dark Studio'] : ['Quick', 'Standard', 'Final'];
  if (!['scene', 'quality'].includes(which) || !allowed.includes(name) || !resolved || Object.getPrototypeOf(resolved) !== Object.prototype)
    throw new TypeError('unknown or unresolved preset');
  const scope = which === 'quality' ? PRESERVES_SCENE : new Set(['lights', 'environment', 'background', 'stage', 'camera']);
  if (Object.keys(resolved).some(k => !scope.has(k))) throw new TypeError('preset modifies another scope');
  const applied = copy(resolved);
  if (which === 'scene' && shot.cameraEdited) delete applied.camera;
  return {...copy(shot), ...applied};
}

export class LiveWorkspace {
  #session = 0;
  #revision = 0;
  #serial = 0;
  #active = null; // Preview starts and cancels retain the slot until acknowledged.
  #queuedFinal = null;
  #finalLease = null; // Acquisition blocks Preview even before a native JobId exists.
  #pending = null;
  #dirty = new Set();
  #display = null;
  #presentation = 0;
  #time = 0;
  #enabled = false;
  #mode = 'interactive';
  #capture = null;

  constructor({dragMs = 32, idleMs = 100} = {}) {
    if (!integer(dragMs) || !integer(idleMs)) throw new TypeError('invalid delays');
    this.dragMs = dragMs;
    this.idleMs = idleMs;
  }

  #advance(now) {
    if (!integer(now) || now < this.#time) throw new RangeError('time must be monotonic');
    this.#time = now;
  }

  open(now, {generation, shot}) {
    this.#advance(now);
    this.#enabled = true;
    this.#queuedFinal = null;
    ++this.#session;
    this.#revision = 0;
    this.#display = null;
    this.#dirty.clear();
    this.#mode = 'refine';
    this.#capture = null;
    this.edit(now, {generation, shot, kinds:['document']});
  }

  close(now) {
    this.#advance(now);
    this.#enabled = false;
    this.#queuedFinal = null;
    this.#pending = null;
    this.#display = null;
    this.#dirty.clear();
  }

  edit(now, {generation, shot, kinds, dragging = false}) {
    this.#advance(now);
    if (!this.#enabled || !integer(generation) || !Array.isArray(kinds) || !kinds.length ||
        kinds.some(x => !TRANSPORT.has(x) && x !== 'presentation'))
      throw new TypeError('invalid edit');
    if (this.#capture && generation < this.#capture.generation)
      throw new RangeError('engine generation cannot move backwards within a session');
    if (kinds.includes('presentation')) ++this.#presentation;
    const transport = kinds.filter(k => TRANSPORT.has(k));
    if (!transport.length) return;
    // Before the lease is claimed the shot needs this exact editor capture.
    // Once admitted, the Final owns its snapshot independently of new edits.
    this.#queuedFinal = null;
    for (const k of transport) this.#dirty.add(k);
    // Keep an earliest drag deadline across a burst; trailing debounce alone
    // can starve previews until mouse-up. Idle edits may still coalesce.
    const deadline = now + (dragging ? this.dragMs : this.idleMs);
    const due = dragging && this.#pending?.mode === 'interactive' ?
      Math.min(deadline, this.#pending.due) : deadline;
    this.#capture = {generation, shot:copy(shot)};
    this.#pending = {...this.#capture, mode:dragging?'interactive':'refine', due};
    this.#mode = this.#pending.mode;
    ++this.#revision;
  }

  settle(now) {
    this.#advance(now);
    if (!this.#enabled || this.#mode !== 'interactive') return;
    this.#mode = 'refine';
    // Mode changes reuse the newest known shot, never a mouse-up payload.
    this.#pending = {...this.#capture, mode:'refine', due:now+this.idleMs};
  }

  requestFinal(now, intent) {
    this.#advance(now);
    if (!this.#enabled || this.#queuedFinal || this.#finalLease ||
        intent?.action!=='startFinal' || intent.executor!==EXECUTOR ||
        !integer(intent.generation) || intent.generation!==this.#capture?.generation || !intent.shot)
      return false;
    this.#queuedFinal=copy(intent);
    // Restart Preview after Final if its previous picture was incomplete
    // and no newer Preview edit is waiting.
    if (this.#active && !this.#pending)
      this.#pending={...this.#capture,mode:'refine',due:now};
    return true;
  }

  // At most one action per call; native work has a separate lease barrier.
  advance(now) {
    this.#advance(now);
    const a = this.#active;
    if (a) {
      if (!a.cancelling && a.job !== undefined && !a.terminal &&
          (!this.#enabled || this.#queuedFinal!==null || a.captureMismatch || a.key.session !== this.#session ||
           (this.#pending !== null && this.#pending.due <= now))) {
        a.cancelling = true;
        return {action:'cancelPreview', job:copy(a.job), key:a.key};
      }
      return null;
    }
    if (this.#finalLease) return null;
    if (this.#queuedFinal) {
      const intent=this.#queuedFinal;
      this.#queuedFinal=null;
      const key=Object.freeze({session:this.#session,revision:this.#revision,
        generation:intent.generation,serial:++this.#serial});
      this.#finalLease={key};
      return {...intent,key};
    }
    const p = this.#pending;
    if (!p || p.due > now || !this.#enabled) return null;
    this.#pending = null;
    const key = Object.freeze({session:this.#session, revision:this.#revision,
      generation:p.generation, serial:++this.#serial});
    this.#active = {key, sample:0};
    return {action:'startPreview', executor:EXECUTOR, key, mode:p.mode,
      shot:copy(p.shot), dirty:[...this.#dirty].sort()};
  }

  #matches(key) {
    const k = this.#active?.key;
    return k && key && k.session===key.session && k.revision===key.revision &&
      k.generation===key.generation && k.serial===key.serial;
  }

  started(key, job) {
    if (!this.#matches(key) || this.#active.job !== undefined ||
        (!(typeof job === 'string' && job) && !nativeId(job))) return false;
    this.#active.job = copy(job);
    return true;
  }

  // A start refusal has no job (undefined); a submitted job must terminate by
  // its own identity, never merely by a cancel request being sent.
  ended(key, job) {
    if (!this.#matches(key) || !sameJob(this.#active.job, job)) return false;
    if (nativeId(job)) return false;
    this.#active = null;
    return true;
  }

  // This is a separate trusted in-process event, only after the exact
  // JobHandle reports work_released(). It is not a JSON status field.
  workReleased(key, job, released) {
    if (released !== true || !nativeId(job) || !this.#matches(key) ||
        !sameJob(this.#active.job,job)) return false;
    this.#active=null;
    return true;
  }

  #matchesFinal(key) {
    return key===this.#finalLease?.key && this.#finalLease!==null;
  }

  finalStarted(key, status) {
    if (!this.#matchesFinal(key) || this.#finalLease.job || !nativeId(status?.job)) return false;
    // An accepted ID still owns work when the reply's generation, mode,
    // error or status is unexpected. Never release it as a refusal.
    this.#finalLease.job=copy(status.job);
    return true;
  }

  finalRefused(key) {
    if (!this.#matchesFinal(key) || this.#finalLease.job) return false;
    this.#finalLease=null;
    return true;
  }

  finalWorkReleased(key, job, released) {
    if (!this.#matchesFinal(key) || released!==true || !nativeId(job) ||
        !sameJob(this.#finalLease.job,job)) return false;
    this.#finalLease=null;
    return true;
  }

  get preparationReady() { return this.#active===null && this.#queuedFinal===null && this.#finalLease===null; }

  // Real engine wire adapter. JobId.generation does not mean scene_generation.
  // An unexpected scene capture still owns a native job which we must cancel.
  startRpc(key, receipt) {
    // WorkspaceRpc inspects the exact executor/profile, dimensions and quality
    // requested. A changed-but-accepted job still owns the native lease.
    return this.startNative(key, receipt?.start, {discard:receipt?.stale!==false});
  }

  startNative(key, status, {discard=false} = {}) {
    if (!nativeId(status?.job) || !this.started(key,status.job)) return false;
    // Register the exact native lease even when the response is unpublishable.
    // A valid job with incomplete metadata is not a refused submission.
    const phase=status.progress?.phase;
    this.#active.captureMismatch = discard || status.scene_generation !== key.generation || !PHASE.has(phase);
    if (phase === 'cancelling') this.#active.cancelling = true;
    if (TERMINAL.has(phase)) this.#active.terminal = phase;
    this.#active.check = Object.freeze({job:copy(status.job),generation:key.generation,
      width:status.request?.width,height:status.request?.height,samples:status.options?.samples});
    return true;
  }

  statusNative(key, status, film) {
    const a=this.#active;
    const phase=status?.progress?.phase;
    if (!a || !this.#matches(key) || !nativeId(status?.job) ||
        !sameJob(a.job,status.job) || !PHASE.has(phase) ||
        (a.terminal && !(a.terminal==='completed' && phase==='completed' && !a.complete))) return false;
    if (status.scene_generation !== key.generation) a.captureMismatch = true;
    if (phase === 'cancelling') a.cancelling = true;
    const decision=a.check && penumbraCheckpoint(status,a.check,a.lastCheckpoint);
    const complete=decision?.kind==='complete';
    const ok=(complete || decision?.kind==='preview') &&
      this.#accept({key,job:status.job,sample:decision.samples,film},complete);
    if (ok) {
      a.lastCheckpoint=decision;
      a.complete=complete;
    }
    // A terminal receipt blocks cancellation, but completed pixels may be
    // delivered a poll later. Failure/cancellation can never publish them.
    if (TERMINAL.has(phase)) a.terminal = phase;
    return !!ok;
  }

  presentationFrame() {
    return this.#display && {...this.#display,
      presentation:this.#presentation, stale:this.#display.key.revision!==this.#revision};
  }

  accept(frame) {
    // Native publication must prove the captured generation, executor and
    // monotone frame sequence via statusNative; this is the legacy adapter.
    return !nativeId(frame?.job) && this.#accept(frame);
  }

  #accept({key, job, sample, film}, complete=false) {
    const a = this.#active;
    if (!this.#enabled || !this.#matches(key) || a.job === undefined || !sameJob(a.job,job) || a.cancelling || a.captureMismatch || (a.terminal && !complete) ||
        key.session!==this.#session || key.revision!==this.#revision ||
        !integer(sample) || sample <= a.sample || film == null) return false;
    a.sample = sample;
    this.#display = {film, sample, key:a.key,...(complete ? {complete:true} : {})};
    this.#dirty.clear();
    return true;
  }
}
