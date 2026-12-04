@echo off
cd /d C:\Users\weizy\portfolio\rust-rl-task-api
echo start %DATE% %TIME% >> C:\Users\weizy.AMDLAPTOP\api.log
target\debug\rust-rl-task-api.exe >> C:\Users\weizy.AMDLAPTOP\api.log 2>&1
