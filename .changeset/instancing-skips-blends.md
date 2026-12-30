---
default: patch
---

# Instancing no longer compares each blended figure with every earlier one

Many transparent copies of one mesh grouped in quadratic time, though a blend never shares a draw. They are now skipped. The docs of `Figure` also say which of two opaque figures at exactly the same depth shows when instancing groups them.
