#!/usr/bin/env python3
"""Non-test functions in ssx3-game that still reference a removed kernel service (a semaphore,
thread, alarm or handler syscall stub): the register-level code that halts if it runs.

    python3 tools/kernel_users.py
"""
import re,os,sys,collections
root=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','crates','ssx3-game','src')
STUB=r"ee::s[0-9]+::(CreateSema|DeleteSema|SignalSema|iSignalSema|WaitSema|PollSema|CreateThread|_StartThread|StartThread|DeleteThread|TerminateThread|SleepThread|WakeupThread|_iWakeupThread|SetAlarm|iSetAlarm|ReleaseAlarm|AddIntcHandler|AddDmacHandler|RemoveIntcHandler|RemoveDmacHandler|ChangeThreadPriority|ReferThreadStatus|GetThreadId|SuspendThread|ExitDeleteThread|_iSuspendThread)\b|0x0042_3(da0|db0|dc0|dd0|de0|df0|ba0|bc0|bb0|bf0|cc0|cd0|ce0|d20|b20|b30|b80|a80|a90|ab0|ac0|aa0|ad0|c30|ca0|c90)|\b(CREATE_SEMA|DELETE_SEMA|SIGNAL_SEMA|I_SIGNAL_SEMA|WAIT_SEMA|POLL_SEMA|CREATE_THREAD|START_THREAD|SLEEP_THREAD|WAKEUP_THREAD|SET_ALARM|I_SET_ALARM|GET_THREAD_ID|CHANGE_THREAD_PRIORITY|REFER_THREAD_STATUS|ADD_INTC_HANDLER|ADD_DMAC_HANDLER)\b"
hits=collections.defaultdict(set)
for d,_,fs in os.walk(root):
    for f in fs:
        if not f.endswith('.rs'): continue
        p=os.path.join(d,f); L=open(p).read().split('\n')
        # test region: from first '#[cfg(test)]' followed by 'mod' to end (approx)
        test_start=len(L)
        for i,l in enumerate(L):
            if l.strip().startswith('#[cfg(test)]') and i+1<len(L) and re.match(r'\s*(pub(\(\w+\))? )?mod ',L[i+1]):
                test_start=i; break
        fn=None
        for i,l in enumerate(L[:test_start]):
            m=re.match(r'\s*(pub(\([a-z]+\))? )?(async )?fn (\w+)',l)
            if m: fn=m[4]
            if re.search(STUB,l) and not l.strip().startswith('//') and 'const ' not in l and fn:
                hits[(os.path.relpath(p,root),fn)].add(re.search(STUB,l)[0])
for (p,fn),v in sorted(hits.items()): print(p,fn,' '.join(sorted(v)))
