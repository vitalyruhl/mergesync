FROM ubuntu:24.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    acl git python3 samba sudo util-linux && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home lab && mkdir -p /etc/mergesync /srv/share /run/samba /lab \
    && chown lab:lab /lab /srv/share \
    && echo 'lab ALL=(root) NOPASSWD: /usr/local/libexec/mergesync-approval' >/etc/sudoers.d/lab \
    && chmod 0440 /etc/sudoers.d/lab && visudo -c
COPY smb.conf /etc/samba/smb.conf
COPY --chmod=0644 flow.py /flow.py
COPY --chmod=0755 mergesync mergesync-mcp /usr/local/bin/
COPY --chmod=0755 mergesync-approval /usr/local/libexec/mergesync-approval
