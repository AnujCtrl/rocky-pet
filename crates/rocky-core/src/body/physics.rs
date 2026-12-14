//! Gravity, fixed-timestep integration, floor segments and Free Roam. **Owned by W1.**
//!
//! Ports `src/rocky_pet/engine.py` (margins, diagonal speeds, edge bounce) and adds the
//! taskbar floor walker: every monitor's `work.bottom` is a floor segment, Rocky walks on
//! it, turns or falls at its ends, and lands on the next floor below.
