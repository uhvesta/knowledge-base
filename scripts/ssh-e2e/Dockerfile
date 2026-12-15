# A Linux computer to `kb ssh` into: OpenSSH, one user, key sign-in only.
ARG BASE=ubuntu:24.04
FROM ${BASE}
RUN apt-get update \
    && apt-get install -y --no-install-recommends openssh-server ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /run/sshd \
    && useradd --create-home --shell /bin/bash dev \
    && printf 'PasswordAuthentication no\nAllowTcpForwarding yes\n' > /etc/ssh/sshd_config.d/kb.conf
COPY --chown=dev:dev key.pub /home/dev/.ssh/authorized_keys
RUN chmod 700 /home/dev/.ssh && chmod 600 /home/dev/.ssh/authorized_keys
EXPOSE 22
CMD ["/usr/sbin/sshd", "-D", "-e"]
